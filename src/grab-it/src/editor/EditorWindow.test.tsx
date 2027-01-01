/// <reference types="node" />

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { mockWindows } from "@tauri-apps/api/mocks";
import type { ReactNode, Ref } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import EditorWindow from "./EditorWindow";
import type { BackdropPreset, EditorPreferences } from "../settings/api";
import type { OcrLine, ShotText } from "../library/api";
import type { CapturedPointer, EditorStepped, Neighbour } from "./api";
import type { Annotations, Backdrop, Shape, TextShape } from "./model";
import { shownTextCorner } from "./orient";
import type { AnnotateOutcome } from "./aiAnnotate";
import { PREFERENCES_DELAY_MS } from "./preferences";
import { AUTOSAVE_DELAY_MS } from "./useAnnotations";
import type { EditorPreferences_Deserialize, EditorPreferences_Serialize, Value } from "../app/bindings";
import { mockCommands } from "../test/mockCommands";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";

fakeTimersInEachTest();

vi.mock("@tauri-apps/api/path", async () => {
  const { posix } = await import("node:path");
  return { join: posix.join, dirname: posix.dirname };
});

const pointerAt = vi.hoisted(() => ({ x: 0, y: 0 }));
const layerRenders = vi.hoisted(() => ({ areas: [] as { x: number; y: number; width: number; height: number; pixelRatio: number }[] }));
const placed = vi.hoisted(() => ({ at: null as { x: number; y: number } | null }));
const transformTo = vi.hoisted(() => ({ x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }));

vi.mock("react-konva", async () => {
  const { createElement, useImperativeHandle, useMemo } = await import("react");
  const node =
    (kind: string) =>
    ({
      children,
      id,
      name,
      text,
      enabledAnchors,
      padding,
      shouldOverdrawWholeArea,
      draggable,
      visible,
      onMouseDown,
      onDblClick,
      x,
      y,
      width,
      height,
      points,
      data,
      bezier,
      rotation,
      scaleX,
      scaleY,
      onDragMove,
      onDragEnd,
      onTransformEnd,
      rotateEnabled,
      flipEnabled,
      keepRatio,
      rotationSnaps,
      stroke,
      shadowColor,
      fill,
    }: {
      children?: ReactNode;
      id?: string;
      name?: string;
      text?: string;
      enabledAnchors?: string[];
      padding?: number;
      shouldOverdrawWholeArea?: boolean;
      draggable?: boolean;
      visible?: boolean;
      onMouseDown?: (event: unknown) => void;
      onDblClick?: () => void;
      x?: number;
      y?: number;
      width?: number;
      height?: number;
      points?: number[];
      data?: string;
      bezier?: boolean;
      rotation?: number;
      scaleX?: number;
      scaleY?: number;
      onDragMove?: (event: unknown) => void;
      onDragEnd?: (event: unknown) => void;
      onTransformEnd?: (event: unknown) => void;
      rotateEnabled?: boolean;
      flipEnabled?: boolean;
      keepRatio?: boolean;
      rotationSnaps?: number[];
      stroke?: string;
      shadowColor?: string;
      fill?: string;
    }) =>
      createElement(
        "div",
        {
          "data-konva": kind,
          "data-id": id,
          "data-name": name,
          "data-text": text,
          "data-anchors": enabledAnchors?.join(" "),
          "data-padding": padding,
          "data-overdraw": shouldOverdrawWholeArea ? "true" : undefined,
          "data-draggable": draggable === undefined ? undefined : String(draggable),
          "data-visible": visible === undefined ? undefined : String(visible),
          "data-x": x,
          "data-y": y,
          "data-width": width,
          "data-height": height,
          "data-points": points?.join(" "),
          "data-path": data,
          "data-bezier": bezier === undefined ? undefined : String(bezier),
          "data-rotation": rotation,
          "data-scale-x": scaleX,
          "data-scale-y": scaleY,
          "data-rotate-enabled": rotateEnabled === undefined ? undefined : String(rotateEnabled),
          "data-flips": flipEnabled,
          "data-keep-ratio": keepRatio === undefined ? undefined : String(keepRatio),
          "data-rotation-snaps": rotationSnaps?.length,
          "data-stroke": stroke,
          "data-shadow": shadowColor,
          "data-fill": fill,
          onMouseDown: onMouseDown ? (event: { nativeEvent: MouseEvent }) => onMouseDown({ evt: event.nativeEvent }) : undefined,
          onDoubleClick: onDblClick ? () => onDblClick() : undefined,
          onTransitionEnd: onTransformEnd ? () => onTransformEnd(transformEvent()) : undefined,
          onDrag: onDragMove ? (event: { nativeEvent: MouseEvent }) => onDragMove(dragEvent(event.nativeEvent)) : undefined,
          onDragEnd: onDragEnd ? (event: { nativeEvent: MouseEvent }) => onDragEnd(dragEvent(event.nativeEvent)) : undefined,
        },
        children,
      );
  const dragEvent = (evt: MouseEvent) => ({
    evt,
    cancelBubble: false,
    target: {
      x: () => pointerAt.x,
      y: () => pointerAt.y,
      scaleX: () => 1,
      scaleY: () => 1,
      rotation: () => 0,
      scale: () => undefined,
      setAttrs: () => undefined,
      position: (to?: { x: number; y: number }) => {
        if (!to) return { ...pointerAt };
        placed.at = { ...to };
        return undefined;
      },
    },
  });
  const transformEvent = () => ({
    target: {
      x: () => transformTo.x,
      y: () => transformTo.y,
      scaleX: () => transformTo.scaleX,
      scaleY: () => transformTo.scaleY,
      rotation: () => transformTo.rotation,
      scale: () => undefined,
      position: () => undefined,
    },
  });
  const LayerNode = node("Layer");
  const Layer = ({ ref, ...props }: { ref?: Ref<unknown>; children?: ReactNode; name?: string }) => {
    useImperativeHandle(
      ref,
      () => ({
        findOne: () => undefined,
        find: () => [],
        drawHit: () => undefined,
        getChildren: () => [],
        on: () => undefined,
        off: () => undefined,
        toCanvas: (area: { x: number; y: number; width: number; height: number; pixelRatio: number }) => {
          layerRenders.areas.push(area);
          return document.createElement("canvas");
        },
      }),
      [],
    );
    return createElement(LayerNode, props);
  };
  type Handler = ((event: unknown) => void) | undefined;
  const Stage = ({
    ref,
    children,
    onMouseDown,
    onMouseMove,
    onMouseUp,
    onWheel,
    scaleX,
  }: {
    ref?: Ref<unknown>;
    children?: ReactNode;
    scaleX?: number;
    onMouseDown?: Handler;
    onMouseMove?: Handler;
    onMouseUp?: Handler;
    onWheel?: Handler;
  }) => {
    const stage = useMemo(() => {
      const self: Record<string, unknown> = {
        getRelativePointerPosition: () => ({ ...pointerAt }),
        getPointerPosition: () => ({ ...pointerAt }),
        getStage: () => self,
        getParent: () => null,
        getClassName: () => "Stage",
        hasName: () => false,
        name: () => "",
        draggable: () => false,
        setPointersPositions: (event: MouseEvent) => Object.assign(pointerAt, { x: event.clientX, y: event.clientY }),
      };
      return self;
    }, []);
    useImperativeHandle(ref, () => stage, [stage]);
    const target = (element: EventTarget) => {
      if (element instanceof Element && element.closest('[data-name~="line-handle"]')) {
        return {
          getStage: () => stage,
          getParent: () => null,
          getClassName: () => "Circle",
          hasName: (name: string) => name === "line-handle",
          name: () => "line-handle",
          draggable: () => true,
        };
      }
      if (element instanceof Element && element.closest('[data-name="crop-box"]')) {
        let draggable = true;
        return {
          getStage: () => stage,
          getParent: () => null,
          getClassName: () => "Rect",
          hasName: (name: string) => name === "crop-box",
          name: () => "crop-box",
          draggable: (value?: boolean) => (value === undefined ? draggable : ((draggable = value), undefined)),
        };
      }
      if (!(element instanceof Element) || !element.closest('[data-id], [data-name~="annotation"]')) return stage;
      const id = element.closest("[data-id]")?.getAttribute("data-id") ?? "";
      return {
        id: () => id,
        getStage: () => stage,
        getParent: () => null,
        getClassName: () => "Shape",
        hasName: (name: string) => name === "annotation",
        name: () => "annotation",
        draggable: () => true,
      };
    };
    const forward = (handler: Handler) => (event: { nativeEvent: MouseEvent; target: EventTarget }) =>
      handler?.({ evt: event.nativeEvent, target: target(event.target) });
    return createElement(
      "div",
      {
        "data-konva": "Stage",
        "data-scale-x": scaleX,
        onMouseDown: forward(onMouseDown),
        onMouseMove: forward(onMouseMove),
        onMouseUp: forward(onMouseUp),
        onWheel: forward(onWheel),
      },
      children,
    );
  };
  return {
    Stage,
    Layer,
    Shape: node("Shape"),
    Label: node("Label"),
    Tag: node("Tag"),
    Group: node("Group"),
    Arrow: node("Arrow"),
    Line: node("Line"),
    Rect: node("Rect"),
    Ellipse: node("Ellipse"),
    Circle: node("Circle"),
    Text: node("Text"),
    Image: node("Image"),
    Path: node("Path"),
    Transformer: node("Transformer"),
  };
});

const dropListener = vi.hoisted(() => ({
  handler: null as ((event: { payload: { type: string; paths?: string[]; position?: { x: number; y: number } } }) => void) | null,
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: (handler: typeof dropListener.handler) => {
      dropListener.handler = handler;
      return Promise.resolve(() => {
        if (dropListener.handler === handler) dropListener.handler = null;
      });
    },
  }),
}));

const FLATTENED = new Uint8Array([1, 2, 3]);
const flattened = vi.hoisted(() => ({ calls: [] as unknown[], options: [] as unknown[], measured: [] as unknown[][] }));
const MEASURED_BORDERS = vi.hoisted(() => ({ top: 0, right: 80, bottom: 0, left: 0 }));
vi.mock("./flatten", async (original) => ({
  ...(await original<typeof import("./flatten")>()),
  measureBorders: (...args: unknown[]) => {
    flattened.measured.push(args);
    return MEASURED_BORDERS;
  },
  flatten: async (_layer: unknown, doc: unknown, _image: unknown, _format: unknown, options: unknown) => {
    flattened.calls.push(doc);
    flattened.options.push(options);
    return new Uint8Array([1, 2, 3]);
  },
}));

const textBands = vi.hoisted(() => ({ band: null as { top: number; bottom: number } | null, asked: [] as unknown[][] }));
vi.mock("./textBand", async (original) => ({
  ...(await original<typeof import("./textBand")>()),
  imageTextBand: (...args: unknown[]) => {
    textBands.asked.push(args);
    return textBands.band;
  },
}));

const textHeights = vi.hoisted(() => ({ at: null as ((rect: { x: number; y: number }) => number) | null }));
vi.mock("./cover", async (original) => {
  const cover = await original<typeof import("./cover")>();
  return {
    ...cover,
    imageTextHeight: (...args: Parameters<typeof cover.imageTextHeight>) => textHeights.at?.(args[1]) ?? cover.imageTextHeight(...args),
  };
});

class LoadedImage {
  width = 400;
  height = 300;
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  set src(_url: string) {
    setTimeout(() => this.onload?.());
  }
}

const sidecar: Annotations = {
  version: 1,
  shapes: [
    { id: "a1", type: "arrow", color: "#e5484d", strokeWidth: 4, points: [10, 10, 100, 80] },
    { id: "t1", type: "text", color: "#1f2328", x: 20, y: 200, text: "Click here", fontSize: 24 },
    { id: "s1", type: "step", color: "#e5484d", x: 50, y: 50, radius: 16 },
    { id: "s2", type: "step", color: "#e5484d", x: 90, y: 50, radius: 16 },
  ],
  crop: null,
};

interface PreferencesMock {
  stored?: EditorPreferences | Error;
  saved?: EditorPreferences[];
  before?: EditorPreferences[];
  picked?: string | null;
  scaleFactor?: number;
  shotText?: ShotText;
  presets?: BackdropPreset[][];
  favorites?: string[][];
  words?: OcrLine[] | Error | Promise<OcrLine[]>;
  asset?: Promise<ArrayBuffer>;
  faces?: { x: number; y: number; width: number; height: number }[] | Error;
  pointer?: CapturedPointer;
  ai?: { enabled: boolean };
  annotate?: (AnnotateOutcome | Error | Promise<AnnotateOutcome>)[];
  steps?: StepsMock;
  exportTo?: string | null;
  listening?: Record<string, number>;
  fails?: string[];
}

interface StepsMock {
  hasNewer: boolean;
  hasOlder: boolean;
  answer?: EditorStepped | Promise<EditorStepped>;
  stepped: { direction: Neighbour; saved: number }[];
  loads: number;
}

const steps = (overrides: Partial<StepsMock> = {}): StepsMock => ({ hasNewer: true, hasOlder: true, stepped: [], loads: 0, ...overrides });

const sidecarValue = (annotations: Annotations | null) => annotations as unknown as Value | null;

const toWire = (preferences: EditorPreferences) => preferences as unknown as EditorPreferences_Serialize;
const fromWire = (preferences: EditorPreferences_Deserialize) => preferences as unknown as EditorPreferences;

const SHOT_ID = 7;

const PRESET_COPY = "/data/grab-it/backdrop-presets/beach-1700000000000.jpg";

type Call = { cmd: string; payload: unknown };

function mockEditor(
  annotations: Annotations | null = sidecar,
  calls: Call[] = [],
  preferences: PreferencesMock = {},
): Annotations[] {
  const saved: Annotations[] = [];
  const check = (cmd: string) => {
    if (preferences.fails?.includes(cmd)) throw "the disk is full";
  };
  const record = (cmd: string, payload: unknown) => {
    calls.push({ cmd, payload });
    check(cmd);
  };
  mockCommands(
    {
      get_editor_preferences: () => {
        if (preferences.stored instanceof Error) throw preferences.stored;
        return toWire(preferences.stored ?? {});
      },
      set_editor_preferences: (payload) => {
        const sent = fromWire(payload.preferences);
        preferences.saved?.push(sent);
        preferences.before?.push(fromWire(payload.before));
        return toWire(sent);
      },
      set_backdrop_presets: ({ presets }) => {
        check("set_backdrop_presets");
        preferences.presets?.push(presets);
        if (!(preferences.stored instanceof Error)) preferences.stored = { ...preferences.stored, backdropPresets: presets };
        return presets;
      },
      set_favorite_colors: ({ colors }) => {
        check("set_favorite_colors");
        preferences.favorites?.push(colors);
        if (!(preferences.stored instanceof Error)) preferences.stored = { ...preferences.stored, favoriteColors: colors };
        return colors;
      },
      save_backdrop_preset_image: (payload) => {
        record("save_backdrop_preset_image", payload);
        return PRESET_COPY;
      },
      editor_info: () => {
        if (preferences.steps) preferences.steps.loads += 1;
        return {
          path: "/p/originals/shot.png",
          fileName: "shot.png",
          annotations: sidecarValue(annotations),
          scaleFactor: preferences.scaleFactor ?? null,
          pointer: preferences.pointer ?? null,
          hasNewer: preferences.steps?.hasNewer ?? false,
          hasOlder: preferences.steps?.hasOlder ?? false,
        };
      },
      editor_step: ({ direction }) => {
        preferences.steps?.stepped.push({ direction, saved: saved.length });
        check("editor_step");
        return preferences.steps?.answer ?? "moved";
      },
      editor_backdrop_image: (payload) => {
        record("editor_backdrop_image", payload);
        return new ArrayBuffer(4);
      },
      editor_image: () => {
        check("editor_image");
        return new ArrayBuffer(8);
      },
      editor_add_image_file: (payload) => {
        record("editor_add_image_file", payload);
        return "before-1700000000000.png";
      },
      editor_add_clipboard_image: (payload) => {
        record("editor_add_clipboard_image", payload);
        return "pasted-1700000000000.png";
      },
      editor_asset_image: (payload) => {
        record("editor_asset_image", payload);
        return preferences.asset ?? new ArrayBuffer(4);
      },
      editor_save_annotations: (payload) => {
        check("editor_save_annotations");
        saved.push(payload.annotations as unknown as Annotations);
        return null;
      },
      library_shot_id: () => (preferences.shotText ? SHOT_ID : null),
      library_text: () => preferences.shotText ?? { state: "waiting" },
      library_copy_text: (payload) => {
        record("library_copy_text", payload);
        return preferences.shotText?.state === "read" ? preferences.shotText.text : "";
      },
      editor_words: (payload) => {
        record("editor_words", payload);
        if (preferences.words instanceof Error) throw preferences.words;
        return preferences.words ?? [];
      },
      editor_faces: (payload) => {
        record("editor_faces", payload);
        if (preferences.faces instanceof Error) throw preferences.faces;
        return preferences.faces ?? [];
      },
      editor_annotate: (payload) => {
        record("editor_annotate", payload);
        const answer = preferences.annotate?.shift() ?? { state: "needsProvider" };
        if (answer instanceof Error) throw answer;
        return answer;
      },
      hub_open: (payload) => {
        record("hub_open", payload);
        return null;
      },
      editor_pin: (payload) => {
        record("editor_pin", payload);
        return null;
      },
      editor_copy: (payload) => {
        record("editor_copy", payload);
        return null;
      },
    },
    {
      otherwise: (cmd, payload) => {
        switch (cmd) {
          case "get_settings":
            return { saveFolder: "/pictures", lastExportFolder: "/exports", ai: preferences.ai ?? { enabled: true } };
          case "choose_export_file":
            record(cmd, payload);
            return preferences.exportTo === undefined ? "/desktop/edited.png" : preferences.exportTo;
          case "set_last_export_folder":
          case "editor_export":
            record(cmd, payload);
            return null;
          case "plugin:dialog|open":
            return preferences.picked ?? null;
          case "plugin:event|listen": {
            const { event, handler } = payload as { event: string; handler: number };
            (preferences.listening ??= {})[event] = handler;
            return 1;
          }
          case "plugin:event|unlisten":
            return 1;
          case "plugin:window|close":
            record(cmd, payload);
            return null;
          default:
            throw new Error(`unexpected command ${cmd}`);
        }
      },
    },
  );
  return saved;
}

const bytes = (payload: unknown) => Array.from(new Uint8Array(payload as ArrayBuffer));

async function ready() {
  render(<EditorWindow />);
  await waitFor(() => expect(screen.getByTestId("editor")).toHaveAttribute("data-ready", "true"));
  await act(async () => {});
}

const last = <T,>(items: T[]): T | undefined => items[items.length - 1];

const anchors = () => document.querySelector('[data-konva="Transformer"]')?.getAttribute("data-anchors")?.split(" ");

const lineHandle = (which: string) => document.querySelector(`[data-name~="line-handle-${which}"]`) as Element;
const handleAt = (which: string) => [Number(lineHandle(which).getAttribute("data-x")), Number(lineHandle(which).getAttribute("data-y"))];
function dragHandle(which: string, to: [number, number], keys: { shiftKey?: boolean } = {}) {
  Object.assign(pointerAt, { x: to[0], y: to[1] });
  for (const type of ["drag", "dragend"]) fireEvent(lineHandle(which), new MouseEvent(type, { bubbles: true, ...keys }));
}

const shapeIds = () =>
  Array.from(document.querySelectorAll("[data-konva] [data-id]")).map((element) => element.getAttribute("data-id"));

const stage = () => document.querySelector('[data-konva="Stage"]') as Element;
const toolbar = (label: string) => within(document.querySelector(`[role="toolbar"][aria-label="${label}"]`) as HTMLElement);
function namedButton(bar: string, name: string): HTMLButtonElement {
  const buttons = document.querySelectorAll<HTMLButtonElement>(`[role="toolbar"][aria-label="${bar}"] button`);
  const named = Array.from(buttons).filter((button) => (button.getAttribute("aria-label") ?? button.textContent) === name);
  if (named.length !== 1) throw new Error(`Found ${named.length} buttons named "${name}" in ${bar}`);
  return named[0];
}
const barButton = (name: string) => namedButton("Style and actions", name);
const statusButton = (name: string) => within(screen.getByRole("group", { name: "Captures" })).getByRole("button", { name });
const toolButton = (name: string) => namedButton("Annotation tools", name);
const shapeNode = (id: string) => document.querySelector(`[data-id="${id}"]`) as Element;
const select = (id: string) => {
  fireEvent.click(toolButton("Select"));
  fireEvent.mouseDown(shapeNode(id));
};
const clickAt = (x: number, y: number) => drag([x, y], [x, y]);

function drag(
  from: [number, number],
  to: [number, number],
  keys: { metaKey?: boolean; ctrlKey?: boolean; altKey?: boolean; shiftKey?: boolean } = {},
) {
  Object.assign(pointerAt, { x: from[0], y: from[1] });
  fireEvent.mouseDown(stage(), keys);
  Object.assign(pointerAt, { x: to[0], y: to[1] });
  fireEvent.mouseMove(stage(), keys);
  fireEvent.mouseUp(stage(), keys);
}

function holdKey(key: string, ms: number, during?: () => void) {
  const now = vi.spyOn(Date, "now").mockReturnValue(10_000);
  fireEvent.keyDown(window, { key });
  during?.();
  now.mockReturnValue(10_000 + ms);
  fireEvent.keyUp(window, { key });
  now.mockRestore();
}

beforeEach(() => {
  flattened.calls = [];
  flattened.options = [];
  flattened.measured = [];
  layerRenders.areas = [];
  textBands.band = null;
  textBands.asked = [];
  textHeights.at = null;
  Object.assign(transformTo, { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 });
  vi.stubGlobal("Image", LoadedImage);
  window.innerWidth = 1700;
  URL.createObjectURL = vi.fn(() => "blob:capture");
  URL.revokeObjectURL = vi.fn();
});

describe("EditorWindow", () => {
  it("fits a highlighter drag over a line of text with width, straightens near-level freehand drags and keeps steep ones", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.click(toolButton("Highlighter"));
    textBands.band = { top: 50, bottom: 64 };
    drag([20, 58], [120, 60]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(1));
    expect(last(saved)!.shapes[0]).toMatchObject({ type: "highlighter", points: [20, 57, 120, 57], strokeWidth: 18, band: 14 });
    expect(last(textBands.asked)?.[1]).toEqual([20, 58, 120, 60]);
    textBands.band = null;
    drag([20, 100], [120, 102]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(2));
    expect(last(saved)!.shapes[1]).toMatchObject({ type: "highlighter", points: [20, 101, 120, 101], strokeWidth: 18 });
    expect(last(saved)!.shapes[1]).not.toHaveProperty("band");
    drag([20, 120], [80, 180]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(3));
    expect(last(saved)!.shapes[2]).toMatchObject({ type: "highlighter", points: [20, 120, 80, 180], strokeWidth: 18 });
  });

  it("keeps the highlighter's own colour and width across strokes, tool switches, selection edits and reopening", async () => {
    const savedPrefs: EditorPreferences[] = [];
    const saved = mockEditor(
      { version: 1, shapes: [], crop: null },
      [],
      { stored: { color: "#0090ff" }, saved: savedPrefs },
    );
    await ready();
    await waitFor(() => expect(barButton("Colour #0090ff")).toHaveAttribute("aria-pressed", "true"));

    fireEvent.click(toolButton("Highlighter"));
    expect(barButton("Colour #0090ff")).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByLabelText("Custom colour")).toHaveValue("#ffd60a");
    expect(barButton("Width")).toHaveTextContent("4pt");

    fireEvent.click(barButton("Colour #f5a524"));
    fireEvent.keyDown(window, { key: "[" });
    fireEvent.keyDown(window, { key: "[" });
    expect(barButton("Width")).toHaveTextContent("2pt");
    textBands.band = { top: 50, bottom: 64 };
    drag([10, 57], [110, 57]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(1));
    expect(last(saved)!.shapes[0]).toMatchObject({ type: "highlighter", color: "#f5a524", strokeWidth: 16, band: 14 });
    const firstId = last(saved)!.shapes[0].id;

    fireEvent.click(barButton("Colour #30a46c"));
    fireEvent.keyDown(window, { key: "]" });
    fireEvent.keyDown(window, { key: "]" });
    fireEvent.keyDown(window, { key: "]" });
    await waitFor(() =>
      expect(last(saved)!.shapes[0]).toMatchObject({ type: "highlighter", color: "#30a46c", strokeWidth: 20, band: 14 }),
    );

    fireEvent.click(toolButton("Arrow"));
    expect(barButton("Colour #0090ff")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("4pt");

    fireEvent.click(toolButton("Highlighter"));
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("6pt");
    textBands.band = null;
    drag([10, 120], [110, 120]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(2));
    expect(last(saved)!.shapes[1]).toMatchObject({ type: "highlighter", color: "#30a46c", strokeWidth: 24 });
    const secondId = last(saved)!.shapes[1].id;

    fireEvent.click(toolButton("Select"));
    fireEvent.mouseDown(shapeNode(firstId));
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.click(barButton("Colour #e5484d"));
    fireEvent.keyDown(window, { key: "]" });
    fireEvent.keyDown(window, { key: "]" });
    await waitFor(() =>
      expect(last(saved)!.shapes.find((s) => s.id === firstId)).toMatchObject({ color: "#e5484d", strokeWidth: 26, band: 14 }),
    );
    expect(barButton("Colour #e5484d")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("12pt");

    fireEvent.mouseDown(shapeNode(secondId));
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.keyDown(window, { key: "[" });
    fireEvent.keyDown(window, { key: "[" });
    fireEvent.keyDown(window, { key: "[" });
    await waitFor(() =>
      expect(last(saved)!.shapes.find((s) => s.id === secondId)).toMatchObject({ color: "#30a46c", strokeWidth: 12 }),
    );

    fireEvent.click(toolButton("Highlighter"));
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("6pt");
    drag([10, 160], [110, 160]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(3));
    expect(last(saved)!.shapes[2]).toMatchObject({ type: "highlighter", color: "#30a46c", strokeWidth: 24 });

    await waitFor(
      () =>
        expect(last(savedPrefs)).toMatchObject({
          color: "#0090ff",
          highlighterColor: "#30a46c",
          tool: "highlighter",
          widths: { highlighter: 6 },
        }),
      { timeout: PREFERENCES_DELAY_MS + 2000 },
    );
    const persisted = last(savedPrefs)!;
    cleanup();
    const reopenedSaved = mockEditor({ version: 1, shapes: [], crop: null }, [], { stored: persisted });
    await ready();
    await waitFor(() => {
      expect(toolButton("Highlighter")).toHaveAttribute("aria-pressed", "true");
      expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
      expect(barButton("Width")).toHaveTextContent("6pt");
    });
    drag([10, 40], [110, 40]);
    await waitFor(() => expect(last(reopenedSaved)?.shapes).toHaveLength(1));
    expect(last(reopenedSaved)!.shapes[0]).toMatchObject({ type: "highlighter", color: "#30a46c", strokeWidth: 24 });
  });

  it("opens Export in the last folder and remembers the folder chosen", async () => {
    const calls: Call[] = [];
    mockEditor(sidecar, calls);
    await ready();
    fireEvent.click(barButton("Export…"));
    expect(await screen.findByText("Exported to edited.png")).toHaveAttribute("title", "/desktop/edited.png");
    expect(calls.find(({ cmd }) => cmd === "choose_export_file")?.payload).toMatchObject({
      options: { defaultPath: "/exports/shot annotated.png" },
    });
    expect(calls).toContainEqual({ cmd: "set_last_export_folder", payload: { folder: "/desktop" } });
  });

  it.each<[string, string, string]>([
    ["Copy", "editor_copy", "Copy failed: the disk is full"],
    ["Pin", "editor_pin", "Pin failed: the disk is full"],
    ["Export…", "editor_export", "Export failed: the disk is full"],
    ["Copy text", "library_copy_text", "Copy text failed: the disk is full"],
  ])("says why %s failed", async (name, command, message) => {
    mockEditor(sidecar, [], { shotText: { state: "read", text: "Invoice" }, fails: [command] });
    await ready();
    fireEvent.click(await screen.findByRole("button", { name }));
    expect(await screen.findByText(message)).toBeInTheDocument();
  });

  it("exports nothing when the save dialog is cancelled", async () => {
    const calls: Call[] = [];
    mockEditor(sidecar, calls, { exportTo: null });
    await ready();
    fireEvent.click(barButton("Export…"));
    await waitFor(() => expect(calls.map((call) => call.cmd)).toEqual(["choose_export_file"]));
    await act(async () => {});
    expect(flattened.calls).toEqual([]);
    expect(calls).toHaveLength(1);
    expect(screen.queryByText(/^Export/, { selector: ".status-message" })).not.toBeInTheDocument();
  });

  it("stays open when the copy of Ctrl+Enter fails", async () => {
    const calls: Call[] = [];
    mockWindows("editor-1");
    mockEditor(sidecar, calls, { fails: ["editor_copy"] });
    await ready();
    fireEvent.keyDown(window, { key: "Enter", ctrlKey: true });
    expect(await screen.findByText("Copy failed: the disk is full")).toBeInTheDocument();
    expect(calls.map((call) => call.cmd)).toEqual(["editor_copy"]);
  });

  it("says whether the annotations were saved, once an action's note has faded", async () => {
    const fails = ["editor_save_annotations"];
    const saved = mockEditor(sidecar, [], { fails });
    await ready();
    const status = () => document.querySelector(".status-message")?.textContent;
    expect(status()).toBe("");
    select("a1");
    fireEvent.keyDown(window, { key: "Delete" });
    expect(await screen.findByText("Could not save annotations")).toBeInTheDocument();

    fireEvent.click(barButton("Copy"));
    expect(await screen.findByText("Copied to the clipboard.")).toBeInTheDocument();
    await pass(4000);
    expect(status()).toBe("Could not save annotations");

    fails.length = 0;
    select("t1");
    fireEvent.keyDown(window, { key: "Backspace" });
    expect(await screen.findByText("Annotations saved")).toBeInTheDocument();
    expect(saved.map((doc) => doc.shapes.map((shape) => shape.id))).toEqual([["s1", "s2"]]);
  });

  it("says why the capture cannot be shown, and offers nothing to do with it", async () => {
    mockEditor(sidecar, [], { fails: ["editor_image"] });
    render(<EditorWindow />);
    expect(await screen.findByText("the disk is full")).toBeInTheDocument();
    for (const name of ["Copy", "Pin", "Pick colour from capture"]) expect(barButton(name)).toBeDisabled();
    cleanup();

    vi.stubGlobal("Image", class extends LoadedImage {
      override set src(_url: string) {
        setTimeout(() => this.onerror?.());
      }
    });
    mockEditor();
    render(<EditorWindow />);
    expect(await screen.findByText("Could not load the capture.")).toBeInTheDocument();
  });

  it("shows annotations saved by a newer Grab-it as an error and never overwrites them", async () => {
    const saved = mockEditor({ ...sidecar, version: 9 } as unknown as Annotations);
    render(<EditorWindow />);
    expect(await screen.findByText(/version 9/)).toBeInTheDocument();
    fireEvent.click(backdropPanel().getByRole("button", { name: "Sunset gradient" }));
    await pass(AUTOSAVE_DELAY_MS + 100);
    expect(saved).toEqual([]);
  });

  it("draws with Z, selects the lens interior and saves its zoom, shape, line and spot", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    holdKey("z", 10);
    expect(toolButton("Magnify")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("2x")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Round")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Line to spot")).toHaveAttribute("aria-pressed", "false");
    drag([20, 30], [100, 70]);
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ type: "magnify", x: 20, y: 30, width: 80, height: 80, spot: [60, 70], zoom: 2 }));
    const id = last(saved)!.shapes[0].id;
    fireEvent.click(toolButton("Select"));
    fireEvent.mouseDown(stage());
    expect(barButton("Delete")).toBeDisabled();
    fireEvent.mouseDown(shapeNode(id));
    expect(barButton("Delete")).toBeEnabled();
    expect(anchors()).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);
    fireEvent.click(barButton("3x"));
    fireEvent.click(barButton("Square"));
    fireEvent.click(barButton("Line to spot"));
    expect(barButton("3x")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Square")).toHaveAttribute("aria-pressed", "true");
    expect(handleAt("spot")).toEqual([60, 70]);
    dragHandle("spot", [10, 15]);
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ zoom: 3, lens: "square", line: true, spot: [10, 15], x: 20, y: 30 }));
    const line = () => document.querySelector('[data-name="magnify-line"]')!.getAttribute("data-points");
    const before = line();
    Object.assign(pointerAt, { x: 200, y: 140 });
    fireEvent(shapeNode(id), new MouseEvent("drag", { bubbles: true }));
    expect(line()).not.toEqual(before);
    fireEvent(shapeNode(id), new MouseEvent("dragend", { bubbles: true }));
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ x: 200, y: 140, spot: [10, 15] }));
    fireEvent.click(barButton("Round"));
    fireEvent.click(barButton("Line to spot"));
    await waitFor(() => {
      const shape = last(saved)?.shapes[0];
      expect(shape?.type).toBe("magnify");
      if (shape?.type === "magnify") {
        expect(shape.lens).toBeUndefined();
        expect(shape.line).toBeUndefined();
      }
    });
  });

  it("shows the capture with its saved annotations and numbered steps", async () => {
    mockEditor();
    await ready();
    expect(screen.getByText("shot.png")).toBeInTheDocument();
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    expect(document.querySelector('[data-text="Click here"]')).toBeInTheDocument();
    const badges = Array.from(document.querySelectorAll('[data-konva="Group"][data-id] [data-text]')).map((element) =>
      element.getAttribute("data-text"),
    );
    expect(badges).toEqual(["1", "2"]);
    expect(document.querySelector('[data-name="spotlight-dim"]')).not.toBeInTheDocument();
  });

  it("offers every tool in order and switches tools by key", async () => {
    mockEditor();
    await ready();
    const rail = toolbar("Annotation tools");
    expect(rail.getAllByRole("button").map((button) => button.title)).toEqual([
      "Select (V)", "Pan (M)",
      "Arrow (A)", "Line (L)", "Rectangle (R)", "Ellipse (E)", "Freehand (P)",
      "Text (T)", "Callout (K)", "Step (N)", "Stamp (G)", "Highlighter (H)",
      "Blur (B)", "Magnify (Z)", "Spotlight (S)",
      "Crop (C)", "Cut out (X)",
    ]);
    expect(toolButton("Spotlight").querySelector("svg")).toHaveAttribute("aria-hidden", "true");
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "b" });
    expect(toolButton("Blur")).toHaveAttribute("aria-pressed", "true");
  });

  it("selects, deletes and undoes, saving the sidecar each time", async () => {
    const saved = mockEditor();
    await ready();
    select("a1");
    expect(barButton("Delete")).toBeEnabled();

    fireEvent.keyDown(window, { key: "Delete" });
    expect(shapeIds()).toEqual(["t1", "s1", "s2"]);
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["t1", "s1", "s2"]));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["a1", "t1", "s1", "s2"]));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true, shiftKey: true });
    expect(shapeIds()).toEqual(["t1", "s1", "s2"]);
  });

  describe("captured pointer", () => {
    const pointer: CapturedPointer = { x: 120, y: 80, hotX: 2, hotY: 3, width: 12, height: 20, image: "iVBORw0KGgo=" };
    const node = () => document.querySelector('[data-id="captured-pointer"]');
    const pointerButton = () => barButton("Pointer");

    it("is off without a pointer in the capture", async () => {
      mockEditor();
      await ready();
      expect(pointerButton()).toBeDisabled();
      expect(barButton("Pointer look")).toBeDisabled();
      expect(node()).toBeNull();
    });

    it("starts hidden unless the setting shows it, and the button shows and hides it", async () => {
      const saved = mockEditor(null, [], { pointer });
      await ready();
      expect(pointerButton()).toBeEnabled();
      expect(pointerButton()).toHaveAttribute("aria-pressed", "false");
      expect(node()).toBeNull();

      fireEvent.click(pointerButton());
      await waitFor(() => expect(node()).not.toBeNull());
      expect(pointerButton()).toHaveAttribute("aria-pressed", "true");
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: true, x: 120, y: 80, scale: 1 }));

      fireEvent.click(pointerButton());
      expect(node()).toBeNull();
      await waitFor(() => expect(last(saved)?.pointer).toMatchObject({ shown: false }));
    });

    it("moves with Select, resizes from its corners, hides with Delete, and undoes each", async () => {
      const saved = mockEditor(null, [], { pointer, stored: { showPointer: true } });
      await ready();
      await waitFor(() => expect(node()).not.toBeNull());
      expect(node()).toHaveAttribute("data-x", "118");
      expect(node()).toHaveAttribute("data-y", "77");

      fireEvent.click(toolButton("Select"));
      fireEvent.mouseDown(node() as Element);
      expect(anchors()).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);

      Object.assign(pointerAt, { x: 40, y: 60 });
      fireEvent(node() as Element, new MouseEvent("dragend", { bubbles: true }));
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: true, x: 42, y: 63, scale: 1 }));

      fireEvent.keyDown(window, { key: "ArrowRight" });
      await waitFor(() => expect(last(saved)?.pointer).toMatchObject({ x: 43, y: 63 }));
      Object.assign(transformTo, { x: 41, y: 60, scaleX: 2, scaleY: 2 });
      fireEvent.transitionEnd(node() as Element);
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: true, x: 45, y: 66, scale: 2 }));

      fireEvent.keyDown(window, { key: "Delete" });
      expect(node()).toBeNull();
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: false, x: 45, y: 66, scale: 2 }));

      fireEvent.keyDown(window, { key: "z", ctrlKey: true });
      await waitFor(() => expect(node()).toHaveAttribute("data-x", "41"));
      for (let i = 0; i < 3; i += 1) fireEvent.keyDown(window, { key: "z", ctrlKey: true });
      await waitFor(() => expect(node()).toHaveAttribute("data-x", "118"));
    });

    it("keeps its hot spot on the canvas, however far it is dragged or nudged", async () => {
      const saved = mockEditor(null, [], { pointer, stored: { showPointer: true } });
      await ready();
      await waitFor(() => expect(node()).not.toBeNull());
      fireEvent.click(toolButton("Select"));
      fireEvent.mouseDown(node() as Element);
      Object.assign(pointerAt, { x: 900, y: -140 });
      fireEvent(node() as Element, new MouseEvent("drag", { bubbles: true }));
      expect(placed.at).toEqual({ x: 394, y: -3 });
      fireEvent(node() as Element, new MouseEvent("dragend", { bubbles: true }));
      expect(placed.at).toEqual({ x: 394, y: -3 });
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: true, x: 396, y: 0, scale: 1 }));
      fireEvent.keyDown(window, { key: "ArrowUp" });
      fireEvent.keyDown(window, { key: "ArrowLeft" });
      await waitFor(() => expect(last(saved)?.pointer).toMatchObject({ x: 395, y: 0 }));
    });

    it("swaps for a built-in look that points at the same place, and back", async () => {
      const saved = mockEditor(null, [], { pointer, scaleFactor: 2 });
      await ready();
      expect(node()).toBeNull();

      fireEvent.click(barButton("Pointer look"));
      const picker = within(screen.getByRole("dialog", { name: "Pointer look" }));
      expect(picker.getByRole("button", { name: "Captured" })).toHaveAttribute("aria-pressed", "true");

      fireEvent.click(picker.getByRole("button", { name: "Hand" }));
      await waitFor(() => expect(node()).not.toBeNull());
      expect(node()).toHaveAttribute("data-x", "104");
      expect(node()).toHaveAttribute("data-y", "77");
      expect(picker.getByRole("button", { name: "Hand" })).toHaveAttribute("aria-pressed", "true");
      expect(pointerButton()).toHaveAttribute("aria-pressed", "true");
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: true, x: 120, y: 80, scale: 1, look: "hand" }));

      fireEvent.click(picker.getByRole("button", { name: "Text" }));
      await waitFor(() => expect(node()).toHaveAttribute("data-x", "110"));
      expect(node()).toHaveAttribute("data-y", "60");

      fireEvent.click(picker.getByRole("button", { name: "Captured" }));
      await waitFor(() => expect(node()).toHaveAttribute("data-x", "118"));
      await waitFor(() => expect(last(saved)?.pointer).toEqual({ shown: true, x: 120, y: 80, scale: 1 }));

      fireEvent.keyDown(window, { key: "z", ctrlKey: true });
      await waitFor(() => expect(node()).toHaveAttribute("data-x", "110"));

      fireEvent.keyDown(window, { key: "Escape" });
      expect(screen.queryByRole("dialog", { name: "Pointer look" })).toBeNull();
    });

    it("moves up with the image when a strip above it is cut out, and back down on Restore strips", async () => {
      mockEditor(null, [], { pointer, stored: { showPointer: true } });
      await ready();
      await waitFor(() => expect(node()).toHaveAttribute("data-y", "77"));
      fireEvent.keyDown(window, { key: "x" });
      fireEvent.keyUp(window, { key: "x" });
      drag([50, 30], [300, 70]);
      await waitFor(() => expect(node()).toHaveAttribute("data-y", "37"));
      fireEvent.click(barButton("Restore strips"));
      await waitFor(() => expect(node()).toHaveAttribute("data-y", "77"));

      drag([50, 60], [300, 100]);
      await waitFor(() => expect(node()).toBeNull());
      expect(pointerButton()).toHaveAttribute("aria-pressed", "false");
    });
  });

  it("keeps the selection when a key picks Select, and drops it for a drawing tool", async () => {
    const saved = mockEditor();
    await ready();
    select("a1");
    fireEvent.keyDown(window, { key: "v" });
    expect(barButton("Delete")).toBeEnabled();

    fireEvent.keyDown(window, { key: "r" });
    expect(toolButton("Rectangle")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Delete")).toBeDisabled();

    fireEvent.click(barButton("Colour #0090ff"));
    expect(barButton("Colour #0090ff")).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "Delete" });
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    await pass(AUTOSAVE_DELAY_MS + 100);
    expect(saved).toEqual([]);
  });

  describe("several annotations at once", () => {
    const outlines = () => document.querySelectorAll('[data-name="picked-outline"]').length;
    const add = (id: string) => fireEvent.mouseDown(shapeNode(id), { shiftKey: true });

    it("adds to the selection with Shift and drags the set as one undo step", async () => {
      const saved = mockEditor();
      await ready();
      select("a1");
      add("s1");
      expect(outlines()).toBe(2);
      expect(document.querySelector('[data-name~="line-handle"]')).not.toBeInTheDocument();

      Object.assign(pointerAt, { x: 60, y: 45 });
      fireEvent.drag(shapeNode("s1"));
      fireEvent.dragEnd(shapeNode("s1"));
      await waitFor(() => expect(saved).toHaveLength(1));
      expect(saved[0].shapes[0]).toMatchObject({ points: [20, 5, 110, 75] });
      expect(saved[0].shapes[2]).toMatchObject({ x: 60, y: 45 });
      expect(saved[0].shapes[1]).toEqual(sidecar.shapes[1]);
      expect(outlines()).toBe(2);

      fireEvent.click(barButton("Undo"));
      expect(barButton("Undo")).toBeDisabled();

      add("s1");
      expect(outlines()).toBe(0);
      expect(lineHandle("start")).toBeInTheDocument();
    });

    it("keeps the set while it is pressed, and picks one shape on a plain click", async () => {
      mockEditor();
      await ready();
      select("a1");
      add("s1");
      fireEvent.mouseDown(shapeNode("a1"));
      expect(outlines()).toBe(2);
      fireEvent.mouseUp(stage());
      expect(outlines()).toBe(0);
      expect(lineHandle("start")).toBeInTheDocument();
    });

    it("picks what a marquee touches, and more with Shift", async () => {
      mockEditor();
      await ready();
      fireEvent.click(toolButton("Select"));
      Object.assign(pointerAt, { x: 30, y: 30 });
      fireEvent.mouseDown(stage());
      Object.assign(pointerAt, { x: 120, y: 90 });
      fireEvent.mouseMove(stage());
      expect(document.querySelector('[data-name="marquee"]')).toBeInTheDocument();
      expect(outlines()).toBe(3);
      fireEvent.mouseUp(stage());
      expect(document.querySelector('[data-name="marquee"]')).not.toBeInTheDocument();
      expect(outlines()).toBe(3);

      drag([15, 195], [40, 240], { shiftKey: true });
      expect(outlines()).toBe(4);
      clickAt(300, 290);
      expect(outlines()).toBe(0);
      expect(barButton("Delete")).toBeDisabled();
    });

    it("selects all, then nudges, recolours, reorders, duplicates and deletes the set", async () => {
      const saved = mockEditor();
      await ready();
      fireEvent.keyDown(window, { key: "a", ctrlKey: true });
      expect(outlines()).toBe(4);
      fireEvent.keyDown(window, { key: "ArrowRight" });
      fireEvent.keyDown(window, { key: "ArrowRight" });
      fireEvent.click(barButton("Colour #0090ff"));
      await waitFor(() => expect(saved.length).toBeGreaterThan(0));
      expect(last(saved)!.shapes.map((shape) => ("color" in shape ? shape.color : ""))).toEqual(Array(4).fill("#0090ff"));
      expect(last(saved)!.shapes[2]).toMatchObject({ x: 52, y: 50 });
      expect(barButton("Bring forward")).toBeDisabled();
      fireEvent.click(barButton("Undo"));
      fireEvent.click(barButton("Undo"));
      expect(barButton("Undo")).toBeDisabled();

      fireEvent.keyDown(window, { key: "d", ctrlKey: true });
      expect(shapeIds()).toHaveLength(8);
      expect(outlines()).toBe(4);
      fireEvent.keyDown(window, { key: "Delete" });
      expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
      fireEvent.click(barButton("Undo"));
      fireEvent.click(barButton("Undo"));
      expect(barButton("Undo")).toBeDisabled();
    });

    it("selects all from a tool that has no selection", async () => {
      mockEditor();
      await ready();
      fireEvent.click(toolButton("Crop"));
      fireEvent.keyDown(window, { key: "a", metaKey: true });
      expect(toolButton("Select")).toHaveAttribute("aria-pressed", "true");
      expect(outlines()).toBe(4);
    });
  });

  it("makes a run of nudges one undo step, and starts another after a pause", async () => {
    mockEditor();
    await ready();
    select("s1");
    for (let i = 0; i < 4; i += 1) fireEvent.keyDown(window, { key: "ArrowDown" });
    expect(shapeNode("s1")).toHaveAttribute("data-y", "54");
    await pass(1100);
    fireEvent.keyDown(window, { key: "ArrowDown" });
    fireEvent.click(barButton("Undo"));
    expect(shapeNode("s1")).toHaveAttribute("data-y", "54");
    fireEvent.click(barButton("Undo"));
    expect(shapeNode("s1")).toHaveAttribute("data-y", "50");
    expect(barButton("Undo")).toBeDisabled();
  });

  it("removes the sidecar when the first edit is undone, and writes it again after the next", async () => {
    const saved = mockEditor(null);
    await ready();
    drag([10, 10], [90, 60]);
    await waitFor(() => expect(saved).toHaveLength(1));
    fireEvent.click(barButton("Undo"));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toBeNull();
    fireEvent.click(barButton("Redo"));
    await waitFor(() => expect(saved).toHaveLength(3));
    expect(saved[2].shapes).toHaveLength(1);
  });

  it("keeps an empty sidecar that was there before", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    drag([10, 10], [90, 60]);
    await waitFor(() => expect(saved).toHaveLength(1));
    fireEvent.click(barButton("Undo"));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toMatchObject({ version: 1, shapes: [] });
  });

  it("types several lines with Shift+Enter in the text's own size and colour, hiding the text it edits", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Select"));
    fireEvent.doubleClick(shapeNode("t1"));
    const box = screen.getByRole("textbox", { name: "Text" });
    expect(box).toHaveValue("Click here");
    expect(box).toHaveStyle({ color: "#1f2328" });
    expect(shapeNode("t1")).toHaveAttribute("data-visible", "false");

    expect(fireEvent.keyDown(box, { key: "Enter", shiftKey: true })).toBe(true);
    fireEvent.change(box, { target: { value: "Click\nhere" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(screen.queryByRole("textbox", { name: "Text" })).not.toBeInTheDocument();
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].shapes[1]).toMatchObject({ x: 20, y: 200, text: "Click\nhere", lineHeight: 1.25 });
    expect(shapeNode("t1")).toHaveAttribute("data-visible", "true");

    fireEvent.doubleClick(shapeNode("t1"));
    fireEvent.change(screen.getByRole("textbox", { name: "Text" }), { target: { value: "Click" } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Text" }), { key: "Enter" });
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1].shapes[1]).not.toHaveProperty("lineHeight");
  });

  it("draws inside a spotlight, and moves a selected one from its inside with Select", async () => {
    const saved = mockEditor({ version: 1, shapes: [{ id: "l1", type: "spotlight", x: 50, y: 50, width: 200, height: 150 }], crop: null });
    await ready();
    const grip = () => document.querySelector('[data-name~="shape-inside"]');
    select("l1");
    expect(grip()).toBeInTheDocument();
    Object.assign(pointerAt, { x: 70, y: 60 });
    fireEvent.drag(grip()!);
    fireEvent.dragEnd(grip()!);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].shapes[0]).toMatchObject({ x: 70, y: 60, width: 200, height: 150 });

    fireEvent.click(toolButton("Rectangle"));
    expect(grip()).not.toBeInTheDocument();
    drag([100, 100], [150, 140]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(2));
  });

  it("draws inside an unfilled box, and selects and moves one from its inside with Select", async () => {
    const box = { color: "#e5484d", strokeWidth: 4, x: 50, y: 50, width: 200, height: 150 };
    const saved = mockEditor({ version: 1, shapes: [{ id: "r1", type: "rect", ...box }, { id: "e1", type: "ellipse", ...box, width: 80 }, { id: "f1", type: "rect", ...box, fill: true }], crop: null });
    await ready();
    const inner = () => Array.from(document.querySelectorAll('[data-name~="shape-inside"]'));
    fireEvent.click(toolButton("Select"));
    expect(inner().map((node) => node.getAttribute("data-konva"))).toEqual(["Rect", "Ellipse"]);
    fireEvent.mouseDown(inner()[0]);
    Object.assign(pointerAt, { x: 70, y: 60 });
    fireEvent.drag(inner()[0]);
    expect(shapeNode("r1")).toHaveAttribute("data-x", "70");
    fireEvent.dragEnd(inner()[0]);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].shapes[0]).toMatchObject({ x: 70, y: 60, width: 200, height: 150 });

    fireEvent.click(toolButton("Arrow"));
    expect(inner()).toHaveLength(0);
    drag([100, 100], [150, 140]);
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(4));
  });

  it("moves a whole set from the inside of one of its boxes", async () => {
    const box = { type: "rect" as const, color: "#e5484d", strokeWidth: 4, y: 50, width: 60, height: 60 };
    const saved = mockEditor({ version: 1, shapes: [{ id: "r1", ...box, x: 20 }, { id: "r2", ...box, x: 120 }], crop: null });
    await ready();
    fireEvent.click(toolButton("Select"));
    fireEvent.keyDown(window, { key: "a", ctrlKey: true });
    const inner = document.querySelector('[data-name~="shape-inside"]')!;
    fireEvent.mouseDown(inner);
    Object.assign(pointerAt, { x: 30, y: 55 });
    fireEvent.drag(inner);
    fireEvent.dragEnd(inner);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].shapes).toEqual([expect.objectContaining({ x: 30, y: 55 }), expect.objectContaining({ x: 130, y: 55 })]);
  });

  describe("scrolling and zooming", () => {
    const zoom = () => screen.getByLabelText("Zoom").textContent;

    it("zooms with the wheel, pans with two fingers and zooms with a pinch", async () => {
      mockEditor();
      await ready();
      expect(zoom()).toBe("100%");
      const now = vi.spyOn(performance, "now").mockReturnValue(1000);
      fireEvent.wheel(stage(), { deltaY: -100 });
      expect(zoom()).toBe("120%");
      now.mockReturnValue(2000);
      fireEvent.wheel(stage(), { deltaX: 3, deltaY: 12 });
      expect(zoom()).toBe("120%");
      fireEvent.wheel(stage(), { deltaX: 3, deltaY: 10, ctrlKey: true });
      expect(zoom()).toBe("109%");
      now.mockRestore();
    });

    it("zooms from the keyboard: in, out, fit and actual size", async () => {
      mockEditor();
      await ready();
      fireEvent.keyDown(window, { key: "=", ctrlKey: true });
      fireEvent.keyDown(window, { key: "+", ctrlKey: true, shiftKey: true });
      expect(zoom()).toBe("144%");
      fireEvent.keyDown(window, { key: "1", ctrlKey: true });
      expect(zoom()).toBe("100%");
      fireEvent.keyDown(window, { key: "-", metaKey: true });
      expect(zoom()).toBe("83%");
      fireEvent.keyDown(window, { key: "0", ctrlKey: true });
      expect(zoom()).toBe("100%");
    });

    it("follows a pinch on a Mac trackpad", async () => {
      mockEditor();
      await ready();
      const canvas = document.querySelector(".editor-canvas")!;
      const pinch = (type: string, scale: number) =>
        fireEvent(canvas, Object.assign(new Event(type, { bubbles: true, cancelable: true }), { scale, clientX: 10, clientY: 10 }));
      pinch("gesturestart", 1);
      pinch("gesturechange", 1.5);
      pinch("gesturechange", 2);
      expect(zoom()).toBe("200%");
      pinch("gesturechange", 0);
      expect(zoom()).toBe("200%");
    });
  });

  it("opens Export with Ctrl+S", async () => {
    const calls: Call[] = [];
    mockEditor(sidecar, calls);
    await ready();
    expect(fireEvent.keyDown(window, { key: "s", ctrlKey: true })).toBe(false);
    await waitFor(() => expect(calls.map(({ cmd }) => cmd)).toContain("editor_export"));
  });

  it("says how many private details it blurred", async () => {
    const word = (text: string, y: number) => ({ text, x: 0, y, width: text.length * 8, height: 40 });
    const line = (text: string, y: number) => ({ text, x: 0, y, width: 300, height: 40, words: [word(text, y)] });
    const saved = mockEditor(sidecar, [], { words: [line("a@example.com", 10), line("b@example.com", 60)], faces: [{ x: 200, y: 100, width: 90, height: 90 }] });
    await ready();
    fireEvent.click(barButton("Blur private details"));
    expect(await screen.findByText("Blurred 3 private details")).toBeInTheDocument();
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].shapes[4]).toMatchObject({ type: "blur", pixelSize: 38 });
  });

  it("draws a blur at the lowest strength once that is picked", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.click(toolButton("Blur"));
    fireEvent.keyDown(window, { key: "[" });
    drag([10, 10], [90, 60]);
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ type: "blur", pixelSize: 8 }));
  });

  it("offers a blur's strength and Solid, and no colours", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Blur"));
    expect(screen.queryByRole("group", { name: "Colour" })).not.toBeInTheDocument();
    drag([10, 10], [90, 60]);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].shapes[4]).toMatchObject({ type: "blur", pixelSize: 12 });
    fireEvent.click(barButton("Strength"));
    fireEvent.change(screen.getByRole("slider", { name: "Strength" }), { target: { value: "4" } });
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ pixelSize: 32 }));
    fireEvent.click(barButton("Solid"));
    expect(screen.queryByRole("button", { name: "Strength" })).not.toBeInTheDocument();
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ solid: true }));
  });

  describe("in a narrow window", () => {
    it("folds order, pointer, rotation and size into More, and opens Resize from it", async () => {
      window.innerWidth = 1100;
      mockEditor();
      await ready();
      expect(screen.queryByRole("button", { name: "Rotate left" })).not.toBeInTheDocument();
      fireEvent.click(barButton("More"));
      const menu = within(screen.getByRole("dialog", { name: "More" }));
      fireEvent.click(menu.getByRole("button", { name: "Rotate left" }));
      expect(barButton("Undo")).toBeEnabled();
      fireEvent.click(menu.getByRole("button", { name: "Resize" }));
      expect(screen.queryByRole("dialog", { name: "More" })).not.toBeInTheDocument();
      const resize = screen.getByRole("dialog", { name: "Resize" });
      expect(resize).toBeInTheDocument();
      fireEvent.keyDown(resize, { key: "Escape" });
      expect(screen.queryByRole("dialog", { name: "Resize" })).not.toBeInTheDocument();
    });

    it("folds the colours and options that do not fit", async () => {
      const widths = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(500);
      const room = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(200);
      try {
        mockEditor();
        await ready();
        fireEvent.click(toolButton("Text"));
        expect(screen.queryByRole("group", { name: "Colour" })).not.toBeInTheDocument();
        fireEvent.click(barButton("Colours"));
        fireEvent.click(barButton("Colour #0090ff"));
        fireEvent.keyDown(window, { key: "Escape" });
        expect(screen.queryByRole("group", { name: "Colour" })).not.toBeInTheDocument();
        fireEvent.click(barButton("Text styles"));
        fireEvent.click(barButton("Outline"));
        expect(barButton("Text styles")).toHaveTextContent("Outline");
        fireEvent.pointerDown(document.body);
        expect(screen.queryByRole("group", { name: "Text style" })).not.toBeInTheDocument();
      } finally {
        widths.mockRestore();
        room.mockRestore();
      }
    });
  });

  it("offers Annotate with AI only while AI is on", async () => {
    const mock: PreferencesMock = { ai: { enabled: false } };
    mockEditor(sidecar, [], mock);
    await ready();
    const button = () => screen.queryByRole("button", { name: "Annotate with AI" });
    expect(button()).not.toBeInTheDocument();
    mock.ai = { enabled: true };
    const changed = mock.listening?.["settings-changed"] ?? 0;
    act(() => (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, event: unknown) => void } }).__TAURI_INTERNALS__.runCallback(changed, { event: "settings-changed", id: 1, payload: null }));
    await waitFor(() => expect(button()).toBeInTheDocument());
  });

  describe("stepping captures", () => {
    it("writes a pending edit to the old sidecar, then steps and loads the next capture afresh", async () => {
      const mock = steps();
      const saved = mockEditor(sidecar, [], { steps: mock });
      await ready();
      expect(mock.loads).toBe(1);
      select("a1");
      fireEvent.keyDown(window, { key: "Delete" });
      expect(shapeIds()).not.toContain("a1");

      fireEvent.click(statusButton("Next capture"));
      await waitFor(() => expect(mock.stepped).toEqual([{ direction: "older", saved: 1 }]));
      expect(saved[0].shapes.map((shape) => shape.id)).not.toContain("a1");

      await waitFor(() => expect(mock.loads).toBe(2));
      await waitFor(() => expect(screen.getByTestId("editor")).toHaveAttribute("data-ready", "true"));
      expect(shapeIds()).toContain("a1");
      expect(barButton("Undo")).toBeDisabled();
      expect(saved).toHaveLength(1);

      fireEvent.click(statusButton("Previous capture"));
      await waitFor(() => expect(mock.stepped.map((step) => step.direction)).toEqual(["older", "newer"]));
    });

    it.each([
      ["the newest capture", { hasNewer: false, hasOlder: true }],
      ["the oldest capture", { hasNewer: true, hasOlder: false }],
      ["a capture with no neighbours", { hasNewer: false, hasOlder: false }],
    ])("offers no step past %s", async (_, neighbours) => {
      const mock = steps(neighbours);
      mockEditor(sidecar, [], { steps: mock });
      await ready();
      expect(statusButton("Previous capture").matches(":disabled")).toBe(!neighbours.hasNewer);
      expect(statusButton("Next capture").matches(":disabled")).toBe(!neighbours.hasOlder);

      const key = neighbours.hasNewer ? "ArrowRight" : "ArrowLeft";
      expect(fireEvent.keyDown(window, { key, altKey: true })).toBe(false);
      await act(async () => {});
      expect(mock.stepped).toEqual([]);
    });

    it.each([false, true])("steps with Left and Right (Alt held: %s)", async (altKey) => {
      const mock = steps();
      mockEditor(sidecar, [], { steps: mock });
      await ready();

      const field = document.createElement("input");
      document.body.append(field);
      fireEvent.keyDown(field, { key: "ArrowRight", altKey });
      field.remove();
      await act(async () => {});
      expect(mock.stepped).toEqual([]);

      expect(fireEvent.keyDown(window, { key: "ArrowRight", altKey })).toBe(false);
      await waitFor(() => expect(mock.stepped.map((step) => step.direction)).toEqual(["older"]));
      await waitFor(() => expect(mock.loads).toBe(2));
      await waitFor(() => expect(screen.getByTestId("editor")).toHaveAttribute("data-ready", "true"));
      await act(async () => {});
      expect(fireEvent.keyDown(window, { key: "ArrowLeft", altKey })).toBe(false);
      await waitFor(() => expect(mock.stepped.map((step) => step.direction)).toEqual(["older", "newer"]));
    });

    it("keeps its capture when another editor already showing the neighbour comes forward", async () => {
      const mock = steps({ answer: "focused" });
      mockEditor(sidecar, [], { steps: mock });
      await ready();
      fireEvent.click(statusButton("Next capture"));
      await waitFor(() => expect(mock.stepped).toHaveLength(1));
      await act(async () => {});
      expect(mock.loads).toBe(1);
    });

    it("says so and stays on its capture when the next one cannot be opened", async () => {
      const mock = steps();
      const fails = ["editor_step"];
      const saved = mockEditor(sidecar, [], { steps: mock, fails });
      await ready();
      fireEvent.click(statusButton("Previous capture"));
      expect(await screen.findByText("Could not open the previous capture: the disk is full")).toBeInTheDocument();
      expect(mock.loads).toBe(1);

      select("a1");
      fireEvent.keyDown(window, { key: "Delete" });
      await waitFor(() => expect(last(saved)?.shapes).toHaveLength(3));
    });

    it("takes no edits while stepping, so none reach the next capture's sidecar", async () => {
      let answer: (stepped: EditorStepped) => void = () => undefined;
      const mock = steps({ answer: new Promise<EditorStepped>((resolve) => (answer = resolve)) });
      const saved = mockEditor(sidecar, [], { steps: mock });
      await ready();
      fireEvent.click(statusButton("Next capture"));
      await waitFor(() => expect(mock.stepped).toEqual([{ direction: "older", saved: 0 }]));

      fireEvent.click(statusButton("Next capture"));
      select("a1");
      fireEvent.keyDown(window, { key: "Delete" });
      await act(async () => answer("moved"));

      await waitFor(() => expect(mock.loads).toBe(2));
      expect(mock.stepped).toHaveLength(1);
      await pass(AUTOSAVE_DELAY_MS + 100);
      expect(saved).toEqual([]);
    });

    it("stays on the capture, with the edit, when the sidecar cannot be written", async () => {
      const mock = steps();
      const fails = ["editor_save_annotations"];
      const saved = mockEditor(sidecar, [], { steps: mock, fails });
      await ready();
      select("a1");
      fireEvent.keyDown(window, { key: "Delete" });

      fireEvent.click(statusButton("Next capture"));
      expect(await screen.findByText("Could not save your edits, so the next capture was not opened.")).toBeInTheDocument();
      expect(mock.stepped).toEqual([]);
      expect(mock.loads).toBe(1);
      expect(saved).toEqual([]);
      expect(shapeIds()).not.toContain("a1");

      expect(barButton("Undo")).toBeEnabled();
      fails.length = 0;
      fireEvent.click(statusButton("Next capture"));
      await waitFor(() => expect(mock.stepped).toEqual([{ direction: "older", saved: 1 }]));
      expect(saved[0].shapes.map((shape) => shape.id)).not.toContain("a1");
    });
  });

  it("resizes text and step badges from the corners only", async () => {
    mockEditor();
    await ready();
    select("a1");
    expect(anchors()).toContain("middle-left");

    const corners = ["top-left", "top-right", "bottom-left", "bottom-right"];
    fireEvent.mouseDown(shapeNode("t1"));
    expect(anchors()).toEqual(corners);
    fireEvent.mouseDown(shapeNode("s1"));
    expect(anchors()).toEqual(corners);
  });

  it("gives a selected arrow bend and end handles instead of the box", async () => {
    mockEditor();
    await ready();
    expect(lineHandle("bend")).toBeNull();
    select("a1");
    expect(handleAt("start")).toEqual([10, 10]);
    expect(handleAt("end")).toEqual([100, 80]);
    expect(handleAt("bend")).toEqual([55, 45]);
    fireEvent.mouseDown(lineHandle("bend"));
    expect(barButton("Delete")).toBeEnabled();
    fireEvent.mouseDown(shapeNode("t1"));
    expect(lineHandle("bend")).toBeNull();
  });

  it("turns and mirrors the line handles with the capture, and bends in capture pixels", async () => {
    const saved = mockEditor();
    await ready();
    const transform = (name: string) => {
      const group = document.querySelector(`[data-konva="Group"][data-name="${name}"]`) as Element;
      return ["data-x", "data-y", "data-rotation", "data-scale-x", "data-scale-y"].map((attr) => group.getAttribute(attr));
    };
    const savedArrow = () => last(saved)?.shapes.find((shape) => shape.id === "a1");
    fireEvent.click(barButton("Rotate right"));
    select("a1");
    expect(transform("oriented")).toEqual(["300", "0", "90", "1", "1"]);
    expect(transform("oriented-handles")).toEqual(transform("oriented"));
    expect(handleAt("bend")).toEqual([55, 45]);

    fireEvent.click(barButton("Flip horizontal"));
    fireEvent.mouseDown(shapeNode("a1"));
    expect(transform("oriented-handles")).toEqual(transform("oriented"));
    expect(transform("oriented")).toEqual(["0", "0", "270", "-1", "1"]);

    const writes = saved.length;
    dragHandle("bend", [55, 15]);
    await waitFor(() => expect(savedArrow()).toMatchObject({ points: [10, 10, 100, 80], control: [55, -15] }));
    expect(saved).toHaveLength(writes + 1);
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(savedArrow()).not.toHaveProperty("control"));
    expect(last(saved)).toMatchObject({ rotation: 90, flipX: true });
  });

  it("bends an arrow from its middle handle, straightens it near the line, and undoes each drag", async () => {
    const saved = mockEditor();
    await ready();
    select("a1");
    const shaft = () => document.querySelector('[data-id="a1"] [data-path]')?.getAttribute("data-path");
    const savedArrow = () => last(saved)?.shapes.find((shape) => shape.id === "a1");

    Object.assign(pointerAt, { x: 55, y: 15 });
    fireEvent.drag(lineHandle("bend"));
    expect(shaft()).toBe("M 10 10 Q 55 -15 100 80");
    expect(handleAt("bend")).toEqual([55, 15]);
    fireEvent.dragEnd(lineHandle("bend"));
    await waitFor(() => expect(savedArrow()).toMatchObject({ points: [10, 10, 100, 80], control: [55, -15] }));

    dragHandle("bend", [57, 47]);
    await waitFor(() => expect(savedArrow()).not.toHaveProperty("control"));
    expect(placed.at).toEqual({ x: 55, y: 45 });
    expect(shaft()).toBe("M 10 10 L 100 80");
    expect(handleAt("bend")).toEqual([55, 45]);

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(handleAt("bend")).toEqual([55, 15]);
    expect(shaft()).toBe("M 10 10 Q 55 -15 100 80");
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(handleAt("bend")).toEqual([55, 45]);
    expect(shaft()).toBe("M 10 10 L 100 80");
  });

  it("sets a session default using the keyboard and uses it for Arrow and Alt-drag", async () => {
    const saved = mockEditor();
    await ready();
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    const picker = barButton("Style");
    picker.focus();
    await user.keyboard(" ");
    const dialog = screen.getByRole("dialog", { name: "Arrow style" });
    expect(within(dialog).getAllByRole("button")).toHaveLength(12);
    const classic = within(dialog).getByRole("button", { name: "Classic", pressed: true });
    expect(classic).toHaveFocus();
    fireEvent.keyDown(classic, { key: "Escape" });
    expect(picker).toHaveFocus();
    expect(screen.queryByRole("dialog", { name: "Arrow style" })).toBeNull();

    await user.keyboard(" ");
    const open = barButton("Open");
    await user.keyboard("{ArrowRight}");
    expect(open).toHaveFocus();
    await user.keyboard(" ");
    expect(picker).toHaveFocus();
    drag([20, 40], [180, 70]);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "arrow", arrowStyle: "open" }));

    fireEvent.click(toolButton("Select"));
    drag([40, 100], [180, 130], { altKey: true });
    await waitFor(() => expect(last(saved)?.shapes[5]).toMatchObject({ type: "arrow", arrowStyle: "open" }));
  });

  it("uses the button foreground for style previews while drawing in the chosen colour", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(barButton("Colour #1f2328"));
    const picker = barButton("Style");
    expect(picker.querySelector("path[fill='currentColor']")).toBeInTheDocument();

    fireEvent.click(picker);
    const dialog = screen.getByRole("dialog", { name: "Arrow style" });
    expect(within(dialog).getByRole("button", { name: "Classic", pressed: true }).querySelector("path[fill='currentColor']")).toBeInTheDocument();
    const outline = within(dialog).getByRole("button", { name: "Outline" });
    expect(outline.querySelector("path[stroke='currentColor']")).toBeInTheDocument();
    fireEvent.click(outline);
    drag([20, 30], [180, 70]);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({
      type: "arrow", arrowStyle: "outline", color: "#1f2328",
    }));
  });

  it("restyles a curve in one undo step and edits an elbow after rotating and flipping the capture", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(barButton("Rotate right"));
    fireEvent.click(barButton("Flip horizontal"));
    select("a1");
    dragHandle("bend", [55, 15]);
    const savedArrow = () => last(saved)?.shapes.find((shape) => shape.id === "a1");
    await waitFor(() => expect(savedArrow()).toHaveProperty("control", [55, -15]));

    const pick = (name: string) => {
      fireEvent.click(barButton("Style"));
      fireEvent.click(within(screen.getByRole("dialog", { name: "Arrow style" })).getByRole("button", { name }));
    };
    pick("Outline");
    expect(handleAt("bend")).toEqual([55, 15]);
    await waitFor(() => expect(savedArrow()).toMatchObject({ arrowStyle: "outline", control: [55, -15] }));
    fireEvent.keyDown(window, { ctrlKey: true, key: "z" });
    await waitFor(() => expect(savedArrow()).not.toHaveProperty("arrowStyle"));
    fireEvent.keyDown(window, { ctrlKey: true, key: "y" });
    await waitFor(() => expect(savedArrow()).toHaveProperty("arrowStyle", "outline"));

    pick("Elbow");
    expect(handleAt("bend")).toEqual([55, 45]);
    dragHandle("bend", [80, 110]);
    expect(handleAt("bend")).toEqual([55, 110]);
    expect(handleAt("start")).toEqual([10, 10]);
    expect(handleAt("end")).toEqual([100, 80]);
    await waitFor(() => expect(savedArrow()).toMatchObject({
      arrowStyle: "elbow", elbow: { axis: "y", at: 110 }, points: [10, 10, 100, 80],
      color: "#e5484d", strokeWidth: 4,
    }));
    fireEvent.keyDown(window, { ctrlKey: true, key: "z" });
    expect(handleAt("bend")).toEqual([55, 45]);
    fireEvent.keyDown(window, { ctrlKey: true, key: "y" });
    expect(handleAt("bend")).toEqual([55, 110]);
  });

  it("moves an arrow's end from its handle, keeping the bend, as one undo step", async () => {
    const saved = mockEditor();
    await ready();
    select("a1");
    const savedArrow = () => last(saved)?.shapes.find((shape) => shape.id === "a1");

    dragHandle("end", [200, 80]);
    await waitFor(() => expect(savedArrow()).toMatchObject({ points: [10, 10, 200, 80] }));
    expect(savedArrow()).not.toHaveProperty("control");
    expect(handleAt("end")).toEqual([200, 80]);

    dragHandle("bend", [105, 20]);
    await waitFor(() => expect(savedArrow()).toHaveProperty("control"));
    dragHandle("start", [10, 80]);
    await waitFor(() => expect(savedArrow()).toMatchObject({ points: [10, 80, 200, 80] }));
    expect(savedArrow()).toHaveProperty("control");

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(handleAt("start")).toEqual([10, 10]);
    expect(handleAt("end")).toEqual([200, 80]);
  });

  it("holds a dragged end to 45° steps from the other end with Shift", async () => {
    const saved = mockEditor();
    await ready();
    select("a1");
    dragHandle("end", [200, 40], { shiftKey: true });
    await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "a1")).toMatchObject({ points: [10, 10, 200, 10] }));
    expect(placed.at).toEqual({ x: 200, y: 10 });
    expect(handleAt("end")).toEqual([200, 10]);
  });

  it("keeps a selected arrow's handles on it while it is dragged", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Select"));
    const arrow = () => shapeNode("a1");
    fireEvent.mouseDown(arrow());
    Object.assign(pointerAt, { x: 5, y: 20 });
    fireEvent.drag(arrow());
    expect(handleAt("start")).toEqual([15, 30]);
    expect(handleAt("end")).toEqual([105, 100]);
    expect(handleAt("bend")).toEqual([60, 65]);
    fireEvent.dragEnd(arrow());
    await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "a1")).toMatchObject({ points: [15, 30, 105, 100] }));
    expect(handleAt("start")).toEqual([15, 30]);
  });

  it("shows the options that fit the active tool", async () => {
    mockEditor();
    await ready();
    expect(screen.queryByRole("button", { name: "Fill" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "r" });
    fireEvent.click(barButton("Fill"));
    expect(barButton("Fill")).toHaveAttribute("aria-pressed", "true");

    fireEvent.keyDown(window, { key: "b" });
    expect(screen.queryByRole("button", { name: "Fill" })).not.toBeInTheDocument();
    expect(barButton("Pixelate")).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(barButton("Smooth"));
    expect(barButton("Smooth")).toHaveAttribute("aria-pressed", "true");

    fireEvent.keyDown(window, { key: "s" });
    expect(toolButton("Spotlight")).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("group", { name: "Blur style" })).not.toBeInTheDocument();
  });

  it("types text where the canvas is clicked, edits it on a double-click, and cancels with Escape", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    const box = () => screen.getByRole("textbox", { name: "Text" });
    fireEvent.click(toolButton("Text"));
    clickAt(40, 60);
    fireEvent.change(box(), { target: { value: "Never mind" } });
    fireEvent.keyDown(box(), { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "Text" })).not.toBeInTheDocument();
    expect(shapeIds()).toEqual([]);

    clickAt(40, 60);
    fireEvent.change(box(), { target: { value: " Click here " } });
    fireEvent.blur(box());
    await waitFor(() => expect(last(saved)?.shapes).toEqual([expect.objectContaining({ type: "text", x: 40, y: 60, text: "Click here", fontSize: 30 })]));

    const id = last(saved)!.shapes[0].id;
    fireEvent.doubleClick(shapeNode(id));
    expect(box()).toHaveValue("Click here");
    fireEvent.keyDown(box(), { key: "b" });
    expect(toolButton("Text")).toHaveAttribute("aria-pressed", "true");
    fireEvent.change(box(), { target: { value: "Click there" } });
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(last(saved)?.shapes).toEqual([expect.objectContaining({ id, x: 40, y: 60, text: "Click there" })]));
    fireEvent.doubleClick(shapeNode(id));
    fireEvent.change(box(), { target: { value: "" } });
    fireEvent.keyDown(box(), { key: "Enter" });
    await waitFor(() => expect(last(saved)?.shapes).toEqual([]));
  });

  it("changes the selected text's style", async () => {
    const saved = mockEditor();
    await ready();
    select("t1");
    const styles = within(screen.getByRole("group", { name: "Text style" }));
    const savedText = () => last(saved)?.shapes.find((shape) => shape.id === "t1");
    expect(styles.getByRole("button", { name: "Plain" })).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(styles.getByRole("button", { name: "Pill" }));
    expect(styles.getByRole("button", { name: "Pill" })).toHaveAttribute("aria-pressed", "true");
    expect(styles.getByRole("button", { name: "Plain" })).toHaveAttribute("aria-pressed", "false");
    expect(document.querySelector('[data-konva="Label"][data-id="t1"] [data-text="Click here"]')).toBeInTheDocument();
    await waitFor(() => expect(savedText()).toMatchObject({ background: true }));

    fireEvent.click(styles.getByRole("button", { name: "Outline" }));
    expect(styles.getByRole("button", { name: "Outline" })).toHaveAttribute("aria-pressed", "true");
    expect(document.querySelector('[data-konva="Label"][data-id="t1"]')).not.toBeInTheDocument();
    expect(document.querySelector('[data-konva="Text"][data-id="t1"]')).toHaveAttribute("data-stroke", "#ffffff");
    await waitFor(() => expect(savedText()).toMatchObject({ textStyle: "outline" }));
    expect(savedText()).not.toHaveProperty("background");

    fireEvent.click(styles.getByRole("button", { name: "Shadow" }));
    expect(document.querySelector('[data-konva="Text"][data-id="t1"]')).toHaveAttribute("data-shadow");
    expect(document.querySelector('[data-konva="Text"][data-id="t1"]')).not.toHaveAttribute("data-stroke");
    await waitFor(() => expect(savedText()).toMatchObject({ textStyle: "shadow" }));

    fireEvent.click(styles.getByRole("button", { name: "Plain" }));
    await waitFor(() => expect(savedText()).not.toHaveProperty("textStyle"));
    expect(savedText()).not.toHaveProperty("background");
  });

  it("draws a text saved with both a pill and a text style as Pill", async () => {
    mockEditor({
      ...sidecar,
      shapes: [{ id: "t2", type: "text", color: "#0090ff", x: 20, y: 20, text: "Both", fontSize: 24, background: true, textStyle: "outline" }],
    });
    await ready();
    expect(document.querySelector('[data-konva="Label"][data-id="t2"] [data-text="Both"]')).toBeInTheDocument();
    select("t2");
    expect(within(screen.getByRole("group", { name: "Text style" })).getByRole("button", { name: "Pill" })).toHaveAttribute("aria-pressed", "true");
  });

  it("dims the capture around its spotlights", async () => {
    mockEditor({ ...sidecar, shapes: [...sidecar.shapes, { id: "sp", type: "spotlight", x: 10, y: 10, width: 100, height: 80 }] });
    await ready();
    expect(document.querySelectorAll('[data-name="spotlight-dim"]')).toHaveLength(1);
    expect(shapeIds()).toContain("sp");
  });

  it("dims a blur outside the spotlight like the capture around it", async () => {
    const spotlight: Shape = { id: "l1", type: "spotlight", x: 10, y: 10, width: 60, height: 60 };
    const blurred = (id: string, x: number): Shape => ({ id, type: "blur", x, y: 20, width: 20, height: 20, pixelSize: 12 });
    mockEditor({ version: 1, shapes: [spotlight, blurred("lit", 20), blurred("dark", 200)], crop: null });
    await ready();
    expect(shapeNode("dark").querySelector('[data-name="spotlight-dim"]')).toBeInTheDocument();
    expect(shapeNode("lit").querySelector('[data-name="spotlight-dim"]')).not.toBeInTheDocument();
  });

  it("keeps a blur lit while it moves along with its spotlight", async () => {
    const spotlight: Shape = { id: "l1", type: "spotlight", x: 10, y: 10, width: 60, height: 60 };
    mockEditor({ version: 1, shapes: [spotlight, { id: "b1", type: "blur", x: 10, y: 20, width: 20, height: 20, pixelSize: 12 }], crop: null });
    await ready();
    fireEvent.keyDown(window, { key: "a", ctrlKey: true });
    fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
    expect(shapeNode("b1").querySelector('[data-name="blur-draft"]')).toBeInTheDocument();
    expect(shapeNode("b1").querySelector('[data-name="spotlight-dim"]')).not.toBeInTheDocument();
  });

  describe("with the keyboard alone", () => {
    const empty: Annotations = { version: 1, shapes: [], crop: null };
    const canvas = () => screen.getByRole("application", { name: "Canvas" });
    const key = (name: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(document.activeElement ?? document.body, { key: name, ...init });
    const tabTo = (element: HTMLElement) => {
      key("Tab");
      act(() => element.focus());
    };
    const shapesOf = (saved: Annotations[]) => last(saved)?.shapes ?? [];

    it("draws a shape in the middle, moves and resizes it, and undoes each run", async () => {
      const saved = mockEditor(empty);
      await ready();
      key("r");
      expect(canvas()).toHaveFocus();
      key("Enter");
      expect(screen.getByText(/^Arrow keys move it/)).toBeInTheDocument();
      await waitFor(() => expect(shapesOf(saved)).toEqual([expect.objectContaining({ type: "rect", x: 134, y: 100, width: 133, height: 100 })]));
      key("ArrowRight");
      key("ArrowDown", { shiftKey: true });
      await pass(1100);
      key("ArrowRight", { altKey: true, shiftKey: true });
      key("ArrowUp", { altKey: true });
      await pass(1500);
      expect(shapesOf(saved)[0]).toMatchObject({ x: 135, y: 110, width: 143, height: 99 });
      key("z", { ctrlKey: true });
      await pass(500);
      expect(shapesOf(saved)[0]).toMatchObject({ x: 135, y: 110, width: 133, height: 100 });
      key("z", { ctrlKey: true });
      await pass(500);
      expect(shapesOf(saved)[0]).toMatchObject({ x: 134, y: 100 });
    });

    it("draws a blur as strong as the text under it needs, also once resized over larger text", async () => {
      textHeights.at = ({ x }) => (x >= 100 ? 60 : 0);
      const saved = mockEditor(empty);
      await ready();
      key("b");
      key("Enter");
      await waitFor(() => expect(shapesOf(saved)[0]).toMatchObject({ type: "blur", pixelSize: 33 }));
      textHeights.at = (rect) => ((rect as { width?: number }).width ?? 0) > 133 ? 120 : 60;
      key("ArrowRight", { altKey: true });
      await pass(1100);
      await waitFor(() => expect(shapesOf(saved)[0]).toMatchObject({ width: 134, pixelSize: 66 }));
    });

    it.each([
      ["a", "arrow"],
      ["h", "highlighter"],
      ["z", "magnify"],
      ["n", "step"],
      ["g", "stamp"],
    ])("draws with %s: %s", async (tool, type) => {
      const saved = mockEditor(empty);
      await ready();
      key(tool);
      key("Enter");
      await waitFor(() => expect(shapesOf(saved).map((shape) => shape.type)).toEqual([type]));
    });

    it("types a text, then goes back to the canvas to move it", async () => {
      const saved = mockEditor(empty);
      await ready();
      key("t");
      key("Enter");
      const box = screen.getByRole("textbox", { name: "Text" });
      fireEvent.change(box, { target: { value: "Here" } });
      fireEvent.keyDown(box, { key: "Enter" });
      expect(canvas()).toHaveFocus();
      key("ArrowLeft");
      await waitFor(() => expect(shapesOf(saved)).toEqual([expect.objectContaining({ type: "text", text: "Here", x: 199, y: 150 })]));
      key("p");
      key("Enter");
      expect(screen.getByText("Freehand needs a mouse")).toBeInTheDocument();
    });

    it("picks one shape after another", async () => {
      const saved = mockEditor();
      await ready();
      key("v");
      key("Enter");
      expect(screen.getByText("Arrow, 1 of 4")).toBeInTheDocument();
      key("Enter", { shiftKey: true });
      expect(screen.getByText("Step, 4 of 4")).toBeInTheDocument();
      key("Delete");
      await waitFor(() => expect(shapesOf(saved).map((shape) => shape.id)).toEqual(["a1", "t1", "s1"]));
    });

    it("crops, moves and resizes the crop, and keeps its ratio", async () => {
      const saved = mockEditor(empty);
      await ready();
      key("c");
      key("Enter");
      await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 40, y: 30, width: 320, height: 240 }));
      key("ArrowLeft", { shiftKey: true });
      key("ArrowDown", { altKey: true, shiftKey: true });
      await pass(1500);
      expect(last(saved)?.crop).toEqual({ x: 30, y: 30, width: 320, height: 250 });
      fireEvent.click(barButton("1:1"));
      tabTo(canvas());
      key("ArrowRight", { altKey: true });
      await pass(1500);
      expect(last(saved)?.crop).toMatchObject({ width: 251, height: 251 });
    });

    it("leaves Enter and the arrows as they were for someone who uses the mouse", async () => {
      const mock = steps();
      const saved = mockEditor({ ...empty, crop: { x: 10, y: 10, width: 100, height: 100 } }, [], { steps: mock });
      await ready();
      key("c");
      fireEvent.pointerDown(canvas());
      act(() => canvas().focus());
      key("Enter");
      key("ArrowRight");
      await pass(1500);
      expect(saved).toEqual([]);
      expect(mock.stepped).toHaveLength(1);
    });
  });

  describe("a blur nudged onto larger text", () => {
    const blur = (id: string, x: number): Shape => ({ id, type: "blur", x, y: 20, width: 20, height: 20, pixelSize: 12 });
    const strengths = (doc: Annotations | undefined) => doc?.shapes.map((shape) => shape.type === "blur" && shape.pixelSize);

    it("gets the strength that text needs, as one undo step with the nudges", async () => {
      textHeights.at = ({ x }) => (x >= 30 ? 90 : 12);
      const saved = mockEditor({ version: 1, shapes: [blur("b1", 10)], crop: null });
      await ready();
      select("b1");
      fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
      fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
      fireEvent.click(barButton("Copy"));
      await waitFor(() => expect(strengths(last(saved))).toEqual([50]));
      expect(last(saved)?.shapes[0]).toMatchObject({ x: 30 });
      fireEvent.keyDown(window, { key: "z", ctrlKey: true });
      await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ x: 10, pixelSize: 12 }));
    });

    it("gets it in a set as well, and keeps the strength picked on the same text", async () => {
      textHeights.at = ({ x }) => (x >= 30 ? 90 : 12);
      const saved = mockEditor({ version: 1, shapes: [blur("b1", 25), blur("b2", 5), blur("b3", 100)], crop: null });
      await ready();
      fireEvent.keyDown(window, { key: "a", ctrlKey: true });
      fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
      await waitFor(() => expect(strengths(last(saved))).toEqual([50, 12, 12]));
    });
  });

  it("duplicates and nudges the selected shape from the keyboard", async () => {
    const saved = mockEditor();
    await ready();
    select("s1");

    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "ArrowUp", shiftKey: true });
    await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "s1")).toMatchObject({ x: 51, y: 40 }));

    fireEvent.keyDown(window, { key: "d", ctrlKey: true });
    expect(shapeIds()).toHaveLength(5);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "step", x: 63, y: 52 }));
    fireEvent.keyDown(window, { key: "ArrowDown" });
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ y: 53 }));
    expect(last(saved)?.shapes.find((shape) => shape.id === "s1")).toMatchObject({ x: 51, y: 40 });
  });

  it("adds a dropped image file at its own size, selected, and draws it", async () => {
    const calls: Call[] = [];
    const saved = mockEditor(sidecar, calls);
    await ready();
    await waitFor(() => expect(dropListener.handler).not.toBeNull());
    dropListener.handler?.({ payload: { type: "over", position: { x: 10, y: 10 } } });
    dropListener.handler?.({ payload: { type: "drop", paths: ["/home/me/before.png"], position: { x: 100, y: 100 } } });

    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(5));
    expect(calls.filter((call) => call.cmd === "editor_add_image_file").map((call) => call.payload)).toEqual([{ path: "/home/me/before.png" }]);
    expect(last(saved)?.shapes[4]).toMatchObject({ type: "image", src: "before-1700000000000.png", width: 400, height: 300 });
    const id = last(saved)?.shapes[4].id as string;
    expect(document.querySelector(`[data-konva="Image"][data-id="${id}"]`)).not.toBeNull();
    expect(anchors()).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);
    fireEvent.keyDown(window, { key: "Delete" });
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(4));
  });

  it("says so when a dropped file cannot be added", async () => {
    const saved = mockEditor(sidecar, [], { fails: ["editor_add_image_file"] });
    await ready();
    await waitFor(() => expect(dropListener.handler).not.toBeNull());
    dropListener.handler?.({ payload: { type: "drop", paths: ["C:\\Users\\me\\notes.txt"], position: { x: 0, y: 0 } } });
    expect(await screen.findByText("Could not add notes.txt: the disk is full")).toBeInTheDocument();
    expect(saved).toEqual([]);
  });

  it("fans out several files dropped together, so none hides another", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    await waitFor(() => expect(dropListener.handler).not.toBeNull());
    dropListener.handler?.({ payload: { type: "drop", paths: ["/a.png", "/b.png"], position: { x: 100, y: 100 } } });
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(2));
    const [first, second] = last(saved)!.shapes as { x: number; y: number }[];
    expect(second).toMatchObject({ x: first.x + 24, y: first.y + 24 });
  });

  it("pastes the clipboard's image just right of the capture and exports the grown canvas", async () => {
    const calls: Call[] = [];
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, calls);
    await ready();
    fireEvent.keyDown(window, { key: "v", ctrlKey: true });

    await waitFor(() =>
      expect(last(saved)?.shapes).toEqual([
        expect.objectContaining({ type: "image", src: "pasted-1700000000000.png", x: 400, y: 0, width: 400, height: 300 }),
      ]),
    );
    expect(calls.map((call) => call.cmd)).toContain("editor_add_clipboard_image");
    expect(screen.getByText("800×300")).toBeInTheDocument();
    fireEvent.click(barButton("Copy"));
    await waitFor(() => expect(last(flattened.calls)).toMatchObject({ crop: null, backdrop: null, rotation: 0 }));
    expect(last(flattened.options)).toMatchObject({ canvas: { x: 0, y: 0, width: 800, height: 300 } });
  });

  it("pastes an image upright beside a turned capture", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null, rotation: 90 });
    await ready();
    fireEvent.keyDown(window, { key: "v", ctrlKey: true });
    await waitFor(() => expect(last(saved)?.shapes).toEqual([expect.objectContaining({ type: "image", rotation: 270, x: 0, y: -400, width: 300, height: 400 })]));
    expect(shapeNode(last(saved)!.shapes[0].id).querySelector('[data-konva="Image"]')).toHaveAttribute("data-rotation", "270");
  });

  it("duplicates down and right as a turned capture shows", async () => {
    const box: Shape = { id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: 100, y: 100, width: 50, height: 40 };
    const saved = mockEditor({ version: 1, shapes: [box], crop: null, rotation: 90 });
    await ready();
    select("r");
    fireEvent.keyDown(window, { key: "d", ctrlKey: true });
    await waitFor(() => expect(last(saved)?.shapes[1]).toMatchObject({ x: 112, y: 88 }));
  });

  it("holds the crop to the canvas left when an added image is deleted, and gives it back on Undo", async () => {
    const image: Shape = { id: "i", type: "image", src: "a.png", x: 400, y: 0, width: 200, height: 300 };
    const crop = { x: 450, y: 0, width: 100, height: 100 };
    mockEditor({ version: 1, shapes: [image], crop });
    await ready();
    expect(screen.getByText("Crop 100×100")).toBeInTheDocument();
    select("i");
    fireEvent.keyDown(window, { key: "Delete" });
    expect(screen.queryByText(/^Crop /)).not.toBeInTheDocument();
    fireEvent.click(barButton("Copy"));
    await waitFor(() => expect(last(flattened.calls)).toMatchObject({ crop: null }));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(screen.getByText("Crop 100×100")).toBeInTheDocument();
  });

  it("keeps Redo after a Delete with nothing left to delete and an Enter on unchanged text", async () => {
    mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.click(toolButton("Text"));
    clickAt(40, 60);
    fireEvent.change(screen.getByRole("textbox", { name: "Text" }), { target: { value: "One" } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Text" }), { key: "Enter" });
    const [id] = shapeIds();
    fireEvent.click(toolButton("Rectangle"));
    drag([100, 100], [150, 150]);
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(barButton("Delete")).toBeDisabled();
    fireEvent.keyDown(window, { key: "Delete" });
    fireEvent.doubleClick(shapeNode(id!));
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Text" }), { key: "Enter" });
    expect(screen.queryByRole("textbox", { name: "Text" })).not.toBeInTheDocument();
    expect(barButton("Redo")).toBeEnabled();
    fireEvent.click(barButton("Redo"));
    expect(shapeIds()).toHaveLength(2);
  });

  it("selects text once typed, so the arrow keys nudge it", async () => {
    const stepped = steps();
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { steps: stepped });
    await ready();
    fireEvent.click(toolButton("Text"));
    clickAt(40, 60);
    fireEvent.change(screen.getByRole("textbox", { name: "Text" }), { target: { value: "Label" } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Text" }), { key: "Enter" });
    fireEvent.keyDown(window, { key: "ArrowRight" });
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ x: 41, y: 60 }));
    expect(stepped.stepped).toEqual([]);
  });

  it("says so when the clipboard's image cannot be pasted", async () => {
    const saved = mockEditor(sidecar, [], { fails: ["editor_add_clipboard_image"] });
    await ready();
    fireEvent.keyDown(window, { key: "v", ctrlKey: true });
    expect(await screen.findByText("Could not paste: the disk is full")).toBeInTheDocument();
    expect(saved).toEqual([]);
  });

  describe("side by side", () => {
    const beside: Annotations = {
      version: 1,
      shapes: [{ id: "i1", type: "image", x: 400, y: 0, width: 400, height: 300, src: "after.png" }],
      crop: null,
    };
    it("pads a backdrop around the whole canvas", async () => {
      const backdrop = { fill: "ocean", padding: 40, radius: 8, shadow: true };
      mockEditor({ ...beside, backdrop });
      await ready();
      expect(screen.getByText("Output 880×380")).toBeInTheDocument();
      fireEvent.click(barButton("Copy"));
      await waitFor(() => expect(flattened.calls).toHaveLength(1));
      expect(last(flattened.calls)).toMatchObject({ crop: null, backdrop });
      expect(last(flattened.options)).toMatchObject({ canvas: { x: 0, y: 0, width: 800, height: 300 }, borders: null });
    });

    it("casts the preview's shadow from the whole content layer, annotations included, as the export does", async () => {
      const backdrop = { fill: "ocean", padding: 40, radius: 8, shadow: true };
      const arrow: Shape = { id: "a9", type: "arrow", points: [450, 250, 700, 280], color: "#e5484d", strokeWidth: 4 };
      mockEditor({ ...beside, shapes: [{ id: "i1", type: "image", x: 400, y: 0, width: 400, height: 200, src: "after.png" }, arrow], backdrop });
      await ready();
      await waitFor(() => expect(layerRenders.areas.length).toBeGreaterThan(0));
      const area = layerRenders.areas[layerRenders.areas.length - 1];
      expect(area.pixelRatio).toBe(1);
      expect(area.width / area.height).toBeCloseTo(800 / 300);
    });

    it("keeps the plain shadow plate for a capture with nothing past it", async () => {
      const arrow: Shape = { id: "a9", type: "arrow", points: [50, 50, 300, 280], color: "#e5484d", strokeWidth: 4 };
      mockEditor({ version: 1, shapes: [arrow], crop: null, backdrop: { fill: "ocean", padding: 40, radius: 8, shadow: true } });
      await ready();
      await pass(50);
      expect(layerRenders.areas).toEqual([]);
    });

    it("turns the whole canvas", async () => {
      mockEditor({ ...beside, rotation: 90 });
      await ready();
      expect(screen.getByText("Output 300×800")).toBeInTheDocument();
      fireEvent.click(barButton("Copy"));
      await waitFor(() => expect(flattened.calls).toHaveLength(1));
      expect(last(flattened.calls)).toMatchObject({ crop: null, rotation: 90 });
      expect(last(flattened.options)).toMatchObject({ canvas: { x: 0, y: 0, width: 800, height: 300 } });
    });

    it("crops across both screenshots", async () => {
      const saved = mockEditor(beside);
      await ready();
      fireEvent.click(toolButton("Crop"));
      drag([350, 0], [700, 300]);
      await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 350, y: 0, width: 350, height: 300 }));
      expect(screen.getByText("Crop 350×300")).toBeInTheDocument();
      fireEvent.click(barButton("Copy"));
      await waitFor(() => expect(flattened.calls).toHaveLength(1));
      expect(last(flattened.calls)).toMatchObject({ crop: { x: 350, y: 0, width: 350, height: 300 } });
    });

    it("crops past a turned capture up to the canvas edge", async () => {
      const saved = mockEditor({ ...beside, rotation: 90 });
      await ready();
      fireEvent.click(toolButton("Crop"));
      drag([0, 200], [300, 900]);
      await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 200, y: 0, width: 600, height: 300 }));
    });
  });

  it("waits for a saved cursor stamp to appear on the layer before copying", async () => {
    let finish: (() => void) | undefined;
    vi.stubGlobal("Image", class extends LoadedImage {
      override set src(url: string) {
        if (url === "blob:capture") super.src = url;
        else finish = () => this.onload?.();
      }
    });
    const calls: Call[] = [];
    mockEditor({ version: 1, shapes: [{ id: "cursor", type: "stamp", name: "cursor-text", x: 50, y: 50, size: 32 }], crop: null }, calls);
    await ready();
    await waitFor(() => expect(finish).toBeDefined());
    const selector = '[data-id="cursor"] [data-konva="Image"]';
    const snapshot = vi.spyOn(await import("./flatten"), "flatten").mockImplementationOnce(async () => {
      expect(document.querySelector(selector)).not.toBeNull();
      return FLATTENED;
    });
    fireEvent.click(barButton("Copy"));
    await act(async () => {});
    expect(snapshot).not.toHaveBeenCalled();
    expect(document.querySelector(selector)).toBeNull();
    await act(async () => finish?.());
    await waitFor(() => expect(calls.some(({ cmd }) => cmd === "editor_copy")).toBe(true));
    expect(snapshot).toHaveBeenCalledOnce();
    snapshot.mockRestore();
  });

  it("waits for an added image still being read before copying and closing", async () => {
    const calls: Call[] = [];
    let finishRead: (bytes: ArrayBuffer) => void = () => undefined;
    const asset = new Promise<ArrayBuffer>((resolve) => {
      finishRead = resolve;
    });
    mockWindows("editor-1");
    mockEditor({ version: 1, shapes: [{ id: "i1", type: "image", x: 400, y: 0, width: 40, height: 30, src: "big.png" }], crop: null }, calls, { asset });
    await ready();
    await waitFor(() => expect(calls).toEqual([{ cmd: "editor_asset_image", payload: { name: "big.png" } }]));

    fireEvent.keyDown(window, { key: "Enter", ctrlKey: true });
    await pass(50);
    expect(calls.map((call) => call.cmd)).not.toContain("editor_copy");

    finishRead(new ArrayBuffer(4));
    await waitFor(() => expect(calls.map((call) => call.cmd)).toEqual(["editor_asset_image", "editor_copy", "plugin:window|close"]));
    expect(document.querySelector('[data-konva="Image"][data-id="i1"]')).not.toBeNull();
    expect(last(flattened.calls)).toMatchObject({ crop: null });
    expect(last(flattened.options)).toMatchObject({ canvas: { x: 0, y: 0, width: 440, height: 300 } });
  });

  it("copies without an added image whose file is gone", async () => {
    const calls: Call[] = [];
    const gone = Promise.reject(new Error("the added image is missing"));
    gone.catch(() => undefined);
    mockEditor({ version: 1, shapes: [{ id: "i1", type: "image", x: 0, y: 0, width: 40, height: 30, src: "gone.png" }], crop: null }, calls, {
      asset: gone,
    });
    await ready();
    fireEvent.click(barButton("Copy"));
    await waitFor(() => expect(calls.map((call) => call.cmd)).toContain("editor_copy"));
  });

  it("brings the selected annotation forward and sends it backward", async () => {
    const saved = mockEditor();
    await ready();
    expect(barButton("Bring forward")).toBeDisabled();
    select("t1");

    fireEvent.click(barButton("Bring forward"));
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["a1", "s1", "t1", "s2"]));
    fireEvent.keyDown(window, { key: "]", code: "BracketRight", ctrlKey: true, altKey: true });
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["a1", "s1", "s2", "t1"]));
    expect(barButton("Bring forward")).toBeDisabled();
    fireEvent.keyDown(window, { key: "[", code: "BracketLeft", ctrlKey: true, altKey: true });
    fireEvent.click(barButton("Send backward"));
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["a1", "t1", "s1", "s2"]));
    expect(last(saved)?.rotation).toBeUndefined();
  });

  it("brings a shape to the front and sends it to the back with Shift, from the keys or the buttons", async () => {
    const saved = mockEditor();
    await ready();
    const order = () => last(saved)?.shapes.map((shape) => shape.id);
    select("a1");
    fireEvent.keyDown(window, { key: "}", code: "BracketRight", ctrlKey: true, altKey: true, shiftKey: true });
    await waitFor(() => expect(order()).toEqual(["t1", "s1", "s2", "a1"]));
    fireEvent.keyDown(window, { key: "{", code: "BracketLeft", ctrlKey: true, altKey: true, shiftKey: true });
    await waitFor(() => expect(order()).toEqual(["a1", "t1", "s1", "s2"]));
    fireEvent.click(barButton("Bring forward"), { shiftKey: true });
    await waitFor(() => expect(order()).toEqual(["t1", "s1", "s2", "a1"]));
    fireEvent.click(barButton("Undo"));
    await waitFor(() => expect(order()).toEqual(["a1", "t1", "s1", "s2"]));
    select("a1");
    fireEvent.click(barButton("Bring forward"));
    fireEvent.click(barButton("Send backward"), { shiftKey: true });
    await waitFor(() => expect(order()).toEqual(["a1", "t1", "s1", "s2"]));
  });

  it("fits the canvas around shapes past the edge when asked, and back", async () => {
    const past: Shape = { id: "r1", type: "rect", color: "#e5484d", strokeWidth: 4, x: 380, y: 100, width: 100, height: 50 };
    const saved = mockEditor({ version: 1, shapes: [past], crop: null });
    await ready();
    const fit = () => barButton("Fit canvas");
    expect(screen.getByText("400×300")).toBeInTheDocument();
    expect(fit()).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(fit());
    expect(screen.getByText("490×300")).toBeInTheDocument();
    await waitFor(() => expect(last(saved)).toMatchObject({ fitCanvas: true, crop: null }));
    fireEvent.click(fit());
    expect(screen.getByText("400×300")).toBeInTheDocument();
    await waitFor(() => expect(last(saved)).not.toHaveProperty("fitCanvas"));
  });

  it("keeps a crop as it is, and says to reset it before fitting the canvas", async () => {
    mockEditor({ ...sidecar, crop: { x: 10, y: 10, width: 100, height: 100 } });
    await ready();
    expect(barButton("Fit canvas")).toBeDisabled();
    expect(barButton("Fit canvas")).toHaveAttribute("title", "Reset the crop to fit the canvas to annotations");
  });

  it("shows the selected shape's colour in the bar, ringing the custom swatch for one of its own", async () => {
    const shape = (id: string, color: string, x: number): Shape => ({ id, type: "rect", color, strokeWidth: 4, x, y: 20, width: 80, height: 80 });
    mockEditor({ version: 1, shapes: [shape("green", "#30a46c", 10), shape("own", "#12A594", 200)], crop: null });
    await ready();
    const custom = screen.getByLabelText("Custom colour");
    expect(barButton("Colour #e5484d")).toHaveAttribute("aria-pressed", "true");
    expect(custom).not.toHaveClass("active");
    select("green");
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Colour #e5484d")).toHaveAttribute("aria-pressed", "false");
    fireEvent.mouseUp(stage());
    select("own");
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "false");
    expect(custom).toHaveClass("active");
    expect(custom).toHaveValue("#12a594");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(barButton("Colour #e5484d")).toHaveAttribute("aria-pressed", "true");
  });

  it("draws from just inside another shape's edge, and picks that shape on a plain click", async () => {
    const saved = mockEditor();
    await ready();
    const press = (id: string, to: [number, number], keys = {}) => {
      Object.assign(pointerAt, { x: 50, y: 40 });
      fireEvent.mouseDown(shapeNode(id), keys);
      Object.assign(pointerAt, { x: to[0], y: to[1] });
      fireEvent.mouseMove(stage(), keys);
      fireEvent.mouseUp(stage(), keys);
    };
    fireEvent.click(toolButton("Rectangle"));
    press("a1", [150, 120]);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "rect", x: 50, y: 40, width: 100, height: 80 }));
    expect(last(saved)?.shapes[0]).toEqual(sidecar.shapes[0]);

    press("a1", [51, 41]);
    expect(lineHandle("bend")).not.toBeNull();
    expect(document.querySelectorAll('[data-name="picked-outline"]')).toHaveLength(0);
    fireEvent.click(toolButton("Callout"));
    select("s1");
    fireEvent.click(toolButton("Arrow"));
    press("a1", [50, 40]);
    await pass(AUTOSAVE_DELAY_MS + 100);
    expect(last(saved)?.shapes).toHaveLength(5);
  });

  it("offers Fit canvas once an edit leaves a shape past the edge", async () => {
    const past: Shape = { id: "r1", type: "rect", color: "#e5484d", strokeWidth: 4, x: 300, y: 100, width: 98, height: 50 };
    const saved = mockEditor({ version: 1, shapes: [past], crop: null });
    await ready();
    const offer = () => document.querySelector(".status-action");
    expect(offer()).toBeNull();
    select("r1");
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(offer()).toBeNull();
    fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
    expect(screen.getByRole("status")).toHaveTextContent("Past the edge is left out");
    fireEvent.click(offer() as Element);
    expect(offer()).toBeNull();
    await waitFor(() => expect(last(saved)).toMatchObject({ fitCanvas: true }));
    expect(screen.getByText("419×300")).toBeInTheDocument();
    expect(document.querySelector('[data-name="canvas-edge"]')).not.toBeNull();
  });

  it("does not mention what already lay past the edge, nor go on about it", async () => {
    const past: Shape = { id: "r1", type: "rect", color: "#e5484d", strokeWidth: 4, x: 380, y: 100, width: 100, height: 50 };
    mockEditor({ version: 1, shapes: [past], crop: null });
    await ready();
    const offer = () => document.querySelector(".status-action");
    expect(offer()).toBeNull();
    vi.useFakeTimers();
    select("r1");
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(offer()).not.toBeNull();
    act(() => void vi.advanceTimersByTime(13000));
    expect(offer()).toBeNull();
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(offer()).toBeNull();
    vi.useRealTimers();
  });

  it("shows the keys in the More menu, and closes it after Fit canvas only", async () => {
    window.innerWidth = 1200;
    mockEditor();
    await ready();
    fireEvent.click(barButton("More"));
    select("s1");
    const menu = screen.getByRole("dialog", { name: "More" });
    const keysOf = (name: string) => within(menu).getByRole("button", { name }).querySelector("kbd")?.textContent;
    expect(keysOf("Bring to front")).toBe("Ctrl+Alt+Shift+]");
    expect(keysOf("Send backward")).toBe("Ctrl+Alt+[");
    fireEvent.click(within(menu).getByRole("button", { name: "Bring to front" }));
    expect(menu).toBeInTheDocument();
    fireEvent.click(within(menu).getByRole("button", { name: "Fit canvas" }));
    expect(menu).not.toBeInTheDocument();
  });

  it("rounds and shadows the capture alone when annotations grow the canvas", async () => {
    const past: Shape = { id: "r1", type: "rect", color: "#e5484d", strokeWidth: 4, x: 380, y: 100, width: 100, height: 50 };
    const backdrop: Backdrop = { fill: "#ffffff", padding: 20, radius: 10, shadow: true };
    mockEditor({ version: 1, shapes: [past], crop: null, backdrop, fitCanvas: true });
    await ready();
    const plate = document.querySelector('[data-konva="Rect"][data-shadow="#000000"]');
    expect(plate).toHaveAttribute("data-width", "400");
    expect(plate).toHaveAttribute("data-height", "300");
    expect(document.querySelector('[data-name="backdrop-shadow"]')).toBeNull();
    expect(document.querySelector('[data-name="canvas-edge"]')).toBeNull();
    expect(screen.getByText("Output 530×340")).toBeInTheDocument();
  });

  it("stands the handles off a small shape, and lets one wholly past the edge be dragged back", async () => {
    const small: Shape = { id: "small", type: "rect", color: "#e5484d", strokeWidth: 2, x: 20, y: 20, width: 20, height: 20 };
    const big: Shape = { ...small, id: "big", x: 100, width: 200, height: 200 };
    mockEditor({ version: 1, shapes: [small, big, { ...big, id: "gone", x: 900 }], crop: null });
    await ready();
    const handles = () => document.querySelector('[data-konva="Transformer"]');
    select("small");
    expect(handles()).toHaveAttribute("data-padding", "12");
    expect(handles()).not.toHaveAttribute("data-overdraw");
    select("big");
    expect(handles()).toHaveAttribute("data-padding", "0");
    expect(document.querySelector('[data-name="outside"]')).not.toBeNull();
    select("gone");
    expect(handles()).toHaveAttribute("data-overdraw", "true");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(document.querySelector('[data-name="outside"]')).toBeNull();
  });

  it("shows coarse blurs while a set is nudged, and filters them once it rests", async () => {
    const blur = (id: string, x: number): Shape => ({ id, type: "blur", x, y: 20, width: 60, height: 40, pixelSize: 12 });
    mockEditor({ version: 1, shapes: [blur("b1", 10), blur("b2", 100), blur("b3", 200)], crop: null });
    await ready();
    const coarse = () => document.querySelectorAll('[data-name="blur-draft"]').length;
    select("b1");
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(coarse()).toBe(0);
    fireEvent.mouseDown(shapeNode("b2"), { shiftKey: true });
    fireEvent.mouseUp(stage());
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(coarse()).toBe(2);
    await pass(1100);
    expect(coarse()).toBe(0);
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(coarse()).toBe(2);
    fireEvent.click(barButton("Copy"));
    expect(coarse()).toBe(0);
  });

  it.each<[string, Shape]>([
    ["blur", { id: "f", type: "blur", x: 100, y: 40, width: 60, height: 40, pixelSize: 12 }],
    ["rectangle", { id: "f", type: "rect", color: "#e5484d", strokeWidth: 2, x: 100, y: 40, width: 60, height: 40 }],
    ["spotlight", { id: "f", type: "spotlight", x: 100, y: 40, width: 60, height: 40 }],
  ])("leaves a %s where it is seen after a side is pulled past the opposite one", async (_name, shape) => {
    const saved = mockEditor({ version: 1, shapes: [shape], crop: null });
    await ready();
    Object.assign(transformTo, { x: 100, y: 40, scaleX: 1, scaleY: -1, rotation: -180 });
    fireEvent.transitionEnd(shapeNode("f"));
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ x: 40, y: 40, width: 60, height: 40 }));
  });

  it("turns over what has no upright side only, so that a text or a step stays upright when pulled past its opposite corner", async () => {
    mockEditor({ ...sidecar, shapes: [...sidecar.shapes, { id: "b1", type: "blur", x: 100, y: 40, width: 60, height: 40, pixelSize: 12 }] });
    await ready();
    const flips = (id: string) => {
      select(id);
      return document.querySelector('[data-konva="Transformer"]')?.getAttribute("data-flips");
    };
    expect([flips("t1"), flips("s1"), flips("b1")]).toEqual(["false", "false", "true"]);
  });

  it("leaves a stroke where it is seen after a side is pulled past the opposite one", async () => {
    const saved = mockEditor({ version: 1, shapes: [{ id: "f", type: "freehand", color: "#e5484d", strokeWidth: 2, points: [10, 20, 30, 50] }], crop: null });
    await ready();
    Object.assign(transformTo, { x: 100, y: 0, scaleX: 1, scaleY: -1, rotation: 180 });
    fireEvent.transitionEnd(shapeNode("f"));
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ points: [90, 20, 70, 50] }));
  });

  it("keeps a cover ready under a blur that starts past the edge, for while it is dragged in", async () => {
    const blur = (id: string, x: number, solid = false): Shape => ({ id, type: "blur", x, y: 20, width: 60, height: 40, pixelSize: 12, ...(solid ? { solid } : {}) });
    mockEditor({ version: 1, shapes: [blur("inside", 40), blur("partly", -30), blur("past", 900), blur("solid", -30, true)], crop: null });
    await ready();
    const under = (id: string) => shapeNode(id).querySelector('[data-name="blur-under"]');
    expect(under("inside")).toBeNull();
    for (const id of ["partly", "past", "solid"]) expect(under(id)).toBeInTheDocument();
  });

  it("covers what a blur being drawn hides in a Copy pressed before the button is let go", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Blur"));
    Object.assign(pointerAt, { x: 300, y: 50 });
    fireEvent.mouseDown(stage());
    Object.assign(pointerAt, { x: 360, y: 90 });
    fireEvent.mouseMove(stage());
    const copied = () => document.querySelector('[data-name="blur-draft"]')?.closest('[data-konva="Layer"]')?.querySelector('[data-id="s1"]');
    expect(copied()).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    await waitFor(() => expect(flattened.calls).toHaveLength(1));
    expect(copied()).toBeInTheDocument();
    Object.assign(pointerAt, { x: 400, y: 120 });
    fireEvent.mouseMove(stage());
    fireEvent.mouseUp(stage());
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "blur", x: 300, y: 50, width: 100, height: 70 }));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(shapeIds()).toHaveLength(4);
  });

  it("goes on dragging a set of blurs after a Copy, as one step to undo", async () => {
    const blur = (id: string, x: number): Shape => ({ id, type: "blur", x, y: 20, width: 60, height: 40, pixelSize: 12 });
    const saved = mockEditor({ version: 1, shapes: [blur("b1", 10), blur("b2", 100)], crop: null });
    await ready();
    fireEvent.keyDown(window, { key: "a", ctrlKey: true });
    const moveTo = (x: number, y: number) => {
      Object.assign(pointerAt, { x, y });
      fireEvent.drag(shapeNode("b1"));
    };
    moveTo(30, 40);
    expect(document.querySelectorAll('[data-name="blur-draft"]')).toHaveLength(2);
    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    await waitFor(() => expect(flattened.calls).toHaveLength(1));
    expect(saved).toEqual([]);

    moveTo(60, 50);
    fireEvent.dragEnd(shapeNode("b1"));
    await waitFor(() => expect(last(saved)?.shapes).toMatchObject([{ x: 60, y: 50 }, { x: 150, y: 50 }]));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(last(saved)?.shapes ?? []).toMatchObject([{ x: 10, y: 20 }, { x: 100, y: 20 }]));
  });

  it("leaves the arrow keys alone when nothing is selected", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "d", ctrlKey: true });
    await pass(AUTOSAVE_DELAY_MS + 100);
    expect(saved).toEqual([]);
  });

  it("rotates the capture from the top bar, one undo step each", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(barButton("Rotate right"));
    await waitFor(() => expect(last(saved)).toMatchObject({ rotation: 90 }));
    expect(screen.getByText("Output 300×400")).toBeInTheDocument();
    expect(last(saved)?.shapes).toEqual(sidecar.shapes);

    fireEvent.click(barButton("Rotate left"));
    fireEvent.click(barButton("Rotate left"));
    await waitFor(() => expect(last(saved)).toMatchObject({ rotation: 270 }));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(last(saved)).not.toHaveProperty("rotation"));
    expect(screen.queryByText(/^Output /)).not.toBeInTheDocument();
  });

  it("rotates with Ctrl+[ and Ctrl+] without changing the width", async () => {
    const saved = mockEditor();
    await ready();
    expect(barButton("Width")).toHaveTextContent("4pt");
    fireEvent.keyDown(window, { key: "]", ctrlKey: true });
    await waitFor(() => expect(last(saved)).toMatchObject({ rotation: 90 }));
    fireEvent.keyDown(window, { key: "[", ctrlKey: true });
    fireEvent.keyDown(window, { key: "[", metaKey: true });
    await waitFor(() => expect(last(saved)).toMatchObject({ rotation: 270 }));
    expect(barButton("Width")).toHaveTextContent("4pt");
  });

  it("flips the capture both ways, and a turn keeps how it shows", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(barButton("Flip horizontal"));
    await waitFor(() => expect(last(saved)).toMatchObject({ flipX: true }));
    expect(barButton("Flip horizontal")).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(barButton("Flip vertical"));
    await waitFor(() => expect(last(saved)).toMatchObject({ flipX: true, flipY: true }));
    fireEvent.click(barButton("Flip horizontal"));
    await waitFor(() => expect(last(saved)).not.toHaveProperty("flipX"));
    fireEvent.click(barButton("Rotate right"));
    await waitFor(() => expect(last(saved)).toMatchObject({ rotation: 90, flipX: true }));
    expect(last(saved)).not.toHaveProperty("flipY");
  });

  it("keeps the corner of a text where it shows on a turned capture when its size changes", async () => {
    const text: Shape = { id: "t", type: "text", color: "#1f2328", x: 100, y: 100, text: "Click here", fontSize: 24 };
    const saved = mockEditor({ version: 1, shapes: [text, { ...text, id: "c", type: "callout", tail: { x: 10, y: 10 } }], crop: null, rotation: 90 });
    await ready();
    const size = { width: 400, height: 300 };
    const turned = { rotation: 90 as const, flipX: false, flipY: false };
    const corners = (shapes: Shape[] = []) => shapes.map((shape) => shownTextCorner(shape as TextShape, size, turned));
    const before = corners([text, text]);
    for (const id of ["t", "c"]) {
      select(id);
      fireEvent.keyDown(window, { key: "]" });
    }
    await waitFor(() => expect(last(saved)?.shapes.filter((shape) => (shape as TextShape).fontSize > 24)).toHaveLength(2));
    corners(last(saved)?.shapes).forEach((corner, index) => {
      expect(corner.x).toBeCloseTo(before[index].x);
      expect(corner.y).toBeCloseTo(before[index].y);
    });
  });

  it("draws where the pointer is on the turned capture", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(barButton("Rotate right"));
    fireEvent.click(toolButton("Rectangle"));
    drag([10, 20], [110, 70]);
    await waitFor(() =>
      expect(last(last(saved)?.shapes ?? [])).toMatchObject({ type: "rect", x: 20, y: 190, width: 50, height: 100 }),
    );
  });

  it("nudges the selected shape the way it shows once turned or flipped", async () => {
    const mock = steps();
    const saved = mockEditor(sidecar, [], { steps: mock });
    await ready();
    fireEvent.click(barButton("Rotate right"));
    select("s1");
    fireEvent.keyDown(window, { key: "ArrowRight" });
    await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "s1")).toMatchObject({ x: 50, y: 49 }));
    fireEvent.click(barButton("Rotate left"));
    fireEvent.click(barButton("Flip horizontal"));
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "s1")).toMatchObject({ x: 51, y: 49 }));
    expect(mock.stepped).toEqual([]);
  });

  it("resizes by width, ratio locked, or by a percentage, and undoes it", async () => {
    const saved = mockEditor();
    await ready();
    const toggle = barButton("Resize");
    fireEvent.click(toggle);
    const panel = within(screen.getByRole("dialog", { name: "Resize" }));
    expect(panel.getByRole("spinbutton", { name: "Width" })).toHaveValue(400);
    expect(panel.getByRole("spinbutton", { name: "Height" })).toHaveValue(300);

    const width = panel.getByRole("spinbutton", { name: "Width" });
    fireEvent.change(width, { target: { value: "200" } });
    expect(panel.getByRole("spinbutton", { name: "Height" })).toHaveValue(150);
    fireEvent.keyDown(width, { key: "Enter" });
    await waitFor(() => expect(last(saved)).toMatchObject({ scale: 0.5 }));
    expect(screen.getByText("Output 200×150")).toBeInTheDocument();

    const percent = panel.getByRole("spinbutton", { name: "Percent" });
    fireEvent.change(percent, { target: { value: "1000" } });
    fireEvent.blur(percent);
    await waitFor(() => expect(last(saved)).toMatchObject({ scale: 4 }));
    expect(screen.getByText("Output 1600×1200")).toBeInTheDocument();

    fireEvent.click(panel.getByRole("button", { name: "100%" }));
    await waitFor(() => expect(last(saved)).not.toHaveProperty("scale"));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(last(saved)).toMatchObject({ scale: 4 }));

    fireEvent.keyDown(panel.getByRole("button", { name: "100%" }), { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Resize" })).not.toBeInTheDocument();
  });

  it("copies the turned, flipped and resized capture", async () => {
    mockEditor();
    await ready();
    fireEvent.click(barButton("Rotate left"));
    fireEvent.click(barButton("Flip vertical"));
    fireEvent.click(barButton("Resize"));
    fireEvent.click(within(screen.getByRole("dialog", { name: "Resize" })).getByRole("button", { name: "50%" }));
    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    await waitFor(() => expect(last(flattened.calls)).toMatchObject({ rotation: 270, flipX: false, flipY: true, scale: 0.5 }));
  });

  it("picks a width from the popover, with a preview, and draws with it", async () => {
    const saved = mockEditor();
    await ready();
    const toggle = barButton("Width");
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggle);
    const panel = within(screen.getByRole("dialog", { name: "Width" }));
    const slider = panel.getByRole("slider", { name: "Width" });
    expect(slider).toHaveAttribute("max", "8");
    expect(slider).toHaveValue("3");
    expect(panel.getByTestId("width-preview")).toHaveAttribute("data-width", "4");

    fireEvent.change(slider, { target: { value: "8" } });
    expect(panel.getByTestId("width-preview")).toHaveAttribute("data-width", "24");
    expect(toggle).toHaveTextContent("24pt");

    drag([10, 10], [120, 90]);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "arrow", strokeWidth: 24 }));

    fireEvent.pointerDown(stage());
    expect(screen.queryByRole("dialog", { name: "Width" })).not.toBeInTheDocument();
    fireEvent.click(toggle);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Width" })).not.toBeInTheDocument();
  });

  it("steps the stroke width with [ and ], keeping one for each tool", async () => {
    mockEditor();
    await ready();
    expect(barButton("Width")).toHaveTextContent("4pt");
    fireEvent.keyDown(window, { key: "]" });
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.keyDown(window, { key: "r" });
    expect(barButton("Width")).toHaveTextContent("4pt");
    for (let i = 0; i < 5; i += 1) fireEvent.keyDown(window, { key: "[" });
    expect(barButton("Width")).toHaveTextContent("1pt");
    fireEvent.keyDown(window, { key: "a" });
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.keyDown(window, { key: "b" });
    expect(screen.queryByRole("button", { name: "Width" })).not.toBeInTheDocument();
  });

  it("opens a 2x capture at its on-screen size, calls it 100%, and zooms from 5% to 1600% of it", async () => {
    mockEditor(sidecar, [], { scaleFactor: 2 });
    await ready();
    const zoom = () => screen.getByLabelText("Zoom").textContent;
    const scale = () => Number(stage().getAttribute("data-scale-x"));
    await waitFor(() => expect(zoom()).toBe("100%"));
    expect(scale()).toBe(0.5);

    const zoomIn = screen.getByRole("button", { name: "Zoom in" });
    for (let i = 0; i < 17; i++) fireEvent.click(zoomIn);
    expect(zoom()).toBe("1600%");
    expect(scale()).toBe(8);
    fireEvent.wheel(stage(), { deltaY: -100 });
    expect(zoom()).toBe("1600%");

    const zoomOut = screen.getByRole("button", { name: "Zoom out" });
    for (let i = 0; i < 33; i++) fireEvent.click(zoomOut);
    expect(zoom()).toBe("5%");
    expect(scale()).toBeCloseTo(0.025);
    fireEvent.wheel(stage(), { deltaY: 100 });
    expect(zoom()).toBe("5%");

    fireEvent.click(screen.getByRole("button", { name: "Fit" }));
    expect(zoom()).toBe("100%");
    expect(scale()).toBe(0.5);
  });

  it("draws on a 2x capture at twice the pixels, so a size looks the same on every screen", async () => {
    const saved = mockEditor(sidecar, [], { scaleFactor: 2 });
    await ready();
    expect(barButton("Width")).toHaveTextContent("4pt");
    drag([200, 20], [300, 90]);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "arrow", strokeWidth: 8 }));
    expect(barButton("Width")).toHaveTextContent("4pt");
    fireEvent.keyDown(window, { key: "]" });
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ strokeWidth: 12 }));
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.keyDown(window, { key: "d", ctrlKey: true });
    await waitFor(() => expect(last(saved)?.shapes[5]).toMatchObject({ points: [224, 44, 324, 114] }));

    fireEvent.keyDown(window, { key: "n" });
    clickAt(200, 150);
    await waitFor(() => expect(last(saved)?.shapes[6]).toMatchObject({ type: "step", radius: 40 }));
    fireEvent.keyDown(window, { key: "h" });
    drag([200, 200], [300, 201]);
    await waitFor(() => expect(last(saved)?.shapes[7]).toMatchObject({ type: "highlighter", strokeWidth: 36 }));
    fireEvent.keyDown(window, { key: "[" });
    await waitFor(() => expect(last(saved)?.shapes[7]).toMatchObject({ strokeWidth: 30 }));

    select("t1");
    expect(barButton("Text size")).toHaveTextContent("12pt");
    fireEvent.keyDown(window, { key: "]" });
    await waitFor(() => expect(last(saved)?.shapes[1]).toMatchObject({ fontSize: 32 }));
  });

  it("changes the width with ⌥-scroll over the canvas instead of zooming", async () => {
    mockEditor();
    await ready();
    const zoom = screen.getByLabelText("Zoom").textContent;
    fireEvent.wheel(stage(), { deltaY: -100, altKey: true });
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.wheel(stage(), { deltaY: 100, altKey: true });
    fireEvent.wheel(stage(), { deltaY: 100, altKey: true });
    expect(barButton("Width")).toHaveTextContent("3pt");
    expect(screen.getByLabelText("Zoom").textContent).toBe(zoom);
  });

  it("sizes text and step badges on their own, not from the stroke width", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "]" });
    fireEvent.keyDown(window, { key: "]" });
    expect(barButton("Width")).toHaveTextContent("8pt");

    fireEvent.keyDown(window, { key: "n" });
    expect(barButton("Badge size")).toHaveTextContent("20pt");
    fireEvent.keyDown(window, { key: "]" });
    expect(barButton("Badge size")).toHaveTextContent("24pt");
    Object.assign(pointerAt, { x: 200, y: 150 });
    fireEvent.mouseDown(stage());
    fireEvent.mouseUp(stage());
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "step", radius: 24 }));

    fireEvent.keyDown(window, { key: "t" });
    expect(barButton("Text size")).toHaveTextContent("30pt");

    select("t1");
    expect(barButton("Text size")).toHaveTextContent("24pt");
    fireEvent.keyDown(window, { key: "]" });
    await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "t1")).toMatchObject({ fontSize: 30 }));
  });

  it("opens with the colour, tool, widths and options saved last time", async () => {
    mockEditor(sidecar, [], {
      stored: { color: "#30a46c", tool: "rect", widths: { rect: 12, text: 48 }, fill: true, textBackground: true, blurMode: "blur" },
    });
    await ready();
    await waitFor(() => expect(toolButton("Rectangle")).toHaveAttribute("aria-pressed", "true"));
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("12pt");
    expect(barButton("Fill")).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "t" });
    expect(barButton("Text size")).toHaveTextContent("48pt");
    expect(within(screen.getByRole("group", { name: "Text style" })).getByRole("button", { name: "Pill" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "b" });
    expect(barButton("Smooth")).toHaveAttribute("aria-pressed", "true");
  });

  it("saves changed preferences once they settle, or as the window goes away", async () => {
    const saved: EditorPreferences[] = [];
    const before: EditorPreferences[] = [];
    mockEditor(sidecar, [], { stored: {}, saved, before });
    await ready();
    await pass(PREFERENCES_DELAY_MS + 100);
    expect(saved).toEqual([]);

    fireEvent.keyDown(window, { key: "4" });
    fireEvent.keyDown(window, { key: "]" });
    fireEvent.keyDown(window, { key: "r" });
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({
      color: "#0090ff",
      tool: "rect",
      widths: { arrow: 6 },
      fill: false,
      textBackground: false,
      blurMode: "pixelate",
    });

    expect(before[0]).toEqual({ color: "#e5484d", tool: "arrow", widths: {}, fill: false, textBackground: false, blurMode: "pixelate" });

    fireEvent.keyDown(window, { key: "1" });
    fireEvent(window, new Event("pagehide"));
    expect(saved).toHaveLength(2);
    expect(saved[1]).toMatchObject({ color: "#e5484d", tool: "rect" });
    expect(before[1]).toEqual(saved[0]);
  });

  it("opens with the text style saved last time, and remembers the one picked", async () => {
    const saved: EditorPreferences[] = [];
    mockEditor(sidecar, [], { stored: { tool: "text", textStyle: "shadow" }, saved });
    await ready();
    const styles = within(await screen.findByRole("group", { name: "Text style" }));
    expect(styles.getByRole("button", { name: "Shadow" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(styles.getByRole("button", { name: "Outline" }));
    await waitFor(() => expect(last(saved)).toMatchObject({ textBackground: false, textStyle: "outline" }));
  });

  it("takes its shortcuts from the keys of a Russian layout, and the colours from a French digit row", async () => {
    mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "к", code: "KeyR" });
    fireEvent.keyUp(window, { key: "к", code: "KeyR" });
    expect(toolButton("Rectangle")).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "ъ", code: "BracketRight" });
    expect(barButton("Width")).toHaveTextContent("6pt");
    fireEvent.keyDown(window, { key: '"', code: "Digit3" });
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    drag([150, 150], [200, 200]);
    fireEvent.keyDown(window, { key: "я", code: "KeyZ", ctrlKey: true });
    expect(barButton("Redo")).toBeEnabled();
    fireEvent.keyDown(window, { key: "a", code: "KeyQ" });
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps today's defaults and saves nothing when preferences cannot load", async () => {
    const saved: EditorPreferences[] = [];
    mockEditor(sidecar, [], { stored: new Error("no settings"), saved });
    await ready();
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
    expect(barButton("Width")).toHaveTextContent("4pt");
    fireEvent.keyDown(window, { key: "3" });
    expect(barButton("Colour #30a46c")).toHaveAttribute("aria-pressed", "true");
    await pass(PREFERENCES_DELAY_MS + 100);
    expect(saved).toEqual([]);
  });

  it("adds, adjusts and removes a backdrop from its panel", async () => {
    const saved = mockEditor();
    await ready();
    const toggle = barButton("Backdrop");
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggle);
    const panel = within(screen.getByRole("dialog", { name: "Backdrop" }));
    expect(panel.getByRole("button", { name: "No backdrop" })).toHaveAttribute("aria-pressed", "true");
    expect(panel.getByRole("slider", { name: "Padding" })).toBeDisabled();
    expect(panel.getByRole("checkbox", { name: "Balance" })).toBeDisabled();
    expect(panel.getByRole("button", { name: "Save as preset" })).toBeDisabled();

    fireEvent.click(panel.getByRole("button", { name: "Sunset gradient" }));
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ fill: "sunset", shadow: true }));
    expect(screen.getByText(/^Output /)).toBeInTheDocument();

    const writes = saved.length;
    const padding = panel.getByRole("slider", { name: "Padding" });
    fireEvent.change(padding, { target: { value: "100" } });
    fireEvent.change(padding, { target: { value: "120" } });
    expect(screen.getByText("Output 640×540")).toBeInTheDocument();
    fireEvent.pointerUp(padding);
    fireEvent.blur(padding);
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ fill: "sunset", padding: 120 }));
    expect(saved).toHaveLength(writes + 1);

    fireEvent.click(panel.getByRole("checkbox", { name: "Shadow" }));
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ shadow: false }));

    fireEvent.click(panel.getByRole("button", { name: "No backdrop" }));
    await waitFor(() => expect(last(saved)).not.toHaveProperty("backdrop"));
    expect(screen.queryByText(/^Output /)).not.toBeInTheDocument();

    fireEvent.keyDown(panel.getByRole("button", { name: "No backdrop" }), { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Backdrop" })).not.toBeInTheDocument();
  });

  it("pins the flattened image, backdrop included", async () => {
    const calls: Call[] = [];
    const backdrop = { fill: "ocean", padding: 40, radius: 8, shadow: true };
    mockEditor({ ...sidecar, backdrop }, calls);
    await ready();
    fireEvent.click(barButton("Pin"));
    await waitFor(() => expect(calls.map((call) => call.cmd)).toEqual(["editor_pin"]));
    expect(bytes(calls[0].payload)).toEqual(Array.from(FLATTENED));
    expect(flattened.calls).toEqual([{ crop: null, backdrop, rotation: 0, flipX: false, flipY: false, scale: 1 }]);
    expect(await screen.findByText("Pinned on top of other windows.")).toBeInTheDocument();
  });

  it("keeps a tool picked with a quick tap of its letter, and lets go of one held down", async () => {
    mockEditor();
    await ready();
    holdKey("b", 400, () => {
      fireEvent.keyDown(window, { key: "b", repeat: true });
      expect(toolButton("Blur")).toHaveAttribute("aria-pressed", "true");
    });
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
    holdKey("b", 50);
    expect(toolButton("Blur")).toHaveAttribute("aria-pressed", "true");
  });

  it("uses a held tool once for a quick drag, then restores the old one", async () => {
    const saved = mockEditor();
    await ready();
    holdKey("r", 100, () => drag([10, 10], [80, 60]));
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "rect", x: 10, y: 10, width: 70, height: 50 }));
  });

  it("puts a held tool back when the window loses focus, as the key up goes elsewhere", async () => {
    mockEditor();
    await ready();
    const now = vi.spyOn(Date, "now").mockReturnValue(10_000);
    fireEvent.keyDown(window, { key: "b" });
    now.mockReturnValue(10_400);
    fireEvent.blur(window);
    now.mockRestore();
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
  });

  it("leaves Space to a button reached with Tab, and pans again after a click", async () => {
    mockEditor();
    await ready();
    const button = barButton("Rotate right");
    fireEvent.keyDown(document.body, { key: "Tab" });
    act(() => button.focus());
    expect(fireEvent.keyDown(button, { key: " " })).toBe(true);
    expect(document.querySelector(".editor-canvas")).not.toHaveClass("tool-pan");
    fireEvent.keyUp(button, { key: " " });
    fireEvent.pointerDown(button);
    expect(fireEvent.keyDown(button, { key: " " })).toBe(false);
    expect(document.querySelector(".editor-canvas")).toHaveClass("tool-pan");
  });

  it("pans while Space is held, without drawing or losing the tool", async () => {
    mockEditor();
    await ready();
    const canvas = document.querySelector(".editor-canvas");
    fireEvent.keyDown(window, { key: " " });
    expect(canvas).toHaveClass("tool-pan");
    drag([10, 10], [80, 60]);
    drag([10, 10], [80, 60], { metaKey: true });
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    fireEvent.keyUp(window, { key: " " });
    expect(canvas).toHaveClass("tool-arrow");
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
  });

  it("stops panning when the window loses focus while Space is held", async () => {
    mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.click(toolButton("Rectangle"));
    fireEvent.keyDown(window, { key: " " });
    fireEvent.blur(window);
    drag([10, 10], [80, 60]);
    expect(shapeIds()).toHaveLength(1);
  });

  it("drops a shape half drawn when Escape is pressed", async () => {
    mockEditor();
    await ready();
    Object.assign(pointerAt, { x: 10, y: 10 });
    fireEvent.mouseDown(stage());
    Object.assign(pointerAt, { x: 90, y: 90 });
    fireEvent.mouseMove(stage());
    expect(shapeIds()).toHaveLength(5);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.mouseUp(stage());
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    expect(barButton("Undo")).toBeDisabled();
  });

  it.each<[string, string, string]>([
    ["Resize", "r", "Resize"],
    ["Backdrop", "r", "Backdrop"],
    ["Annotate with AI", "r", "Annotate with AI"],
    ["Style", "a", "Arrow style"],
    ["Choose stamp", "g", "Stamps"],
  ])("closes the %s panel on a click away or Escape", async (button, key, name) => {
    mockEditor();
    await ready();
    fireEvent.keyDown(window, { key });
    const panel = () => screen.queryByRole("dialog", { name });
    fireEvent.click(barButton(button));
    expect(panel()).toBeInTheDocument();
    fireEvent.pointerDown(panel()!);
    expect(panel()).toBeInTheDocument();
    fireEvent.pointerDown(screen.getByRole("contentinfo"));
    expect(panel()).not.toBeInTheDocument();

    fireEvent.click(barButton(button));
    (panel()!.querySelector(":is(button, input, textarea):not(:disabled)") as HTMLElement).focus();
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(panel()).not.toBeInTheDocument();
    expect(barButton(button)).toHaveFocus();
  });

  it("draws a rectangle on ⌘-drag and an arrow on ⌥-drag, keeping the tool", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Select"));
    drag([10, 10], [80, 60], { metaKey: true });
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "rect", width: 70, height: 50 }));
    drag([100, 100], [150, 120], { altKey: true });
    await waitFor(() => expect(last(saved)?.shapes[5]).toMatchObject({ type: "arrow", points: [100, 100, 150, 120] }));
    expect(toolButton("Select")).toHaveAttribute("aria-pressed", "true");
  });

  it("holds lines to 45° and boxes to squares with Shift", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "l" });
    drag([0, 0], [100, 10], { shiftKey: true });
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "line", points: [0, 0, 100, 0] }));
    fireEvent.keyDown(window, { key: "e" });
    drag([0, 0], [80, 30], { shiftKey: true });
    await waitFor(() => expect(last(saved)?.shapes[5]).toMatchObject({ type: "ellipse", width: 80, height: 80 }));
  });

  it("saves the colour on show as a favourite after the swatches, and removes one on right-click", async () => {
    const favorites: string[][] = [];
    const saved: EditorPreferences[] = [];
    mockEditor(sidecar, [], { stored: { favoriteColors: ["#ff8800"] }, favorites, saved });
    await ready();
    const colours = () => within(screen.getByRole("group", { name: "Colour" }));
    const favourite = await waitFor(() => colours().getByRole("button", { name: "Favourite colour #ff8800" }));
    const save = colours().getByRole("button", { name: "Save colour as favourite" });
    expect(save).toBeDisabled();

    fireEvent.click(favourite);
    expect(favourite).toHaveAttribute("aria-pressed", "true");
    expect(save).toBeDisabled();

    fireEvent.change(colours().getByLabelText("Custom colour"), { target: { value: "#123abc" } });
    expect(save).toBeEnabled();
    fireEvent.click(save);
    expect(colours().getByRole("button", { name: "Favourite colour #123abc" })).toHaveAttribute("aria-pressed", "true");
    expect(save).toBeDisabled();
    await waitFor(() => expect(favorites).toEqual([["#ff8800", "#123abc"]]));

    fireEvent.contextMenu(colours().getByRole("button", { name: "Favourite colour #ff8800" }));
    expect(colours().queryByRole("button", { name: "Favourite colour #ff8800" })).not.toBeInTheDocument();
    await waitFor(() => expect(last(favorites)).toEqual(["#123abc"]));
    await waitFor(() => expect(last(saved)).toMatchObject({ color: "#123abc" }));
    for (const preferences of saved) expect(preferences).not.toHaveProperty("favoriteColors");
    fireEvent.keyDown(window, { key: "1" });
    expect(colours().getByRole("button", { name: "Colour #e5484d" })).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps at most 8 favourites", async () => {
    const full = Array.from({ length: 8 }, (_, i) => `#0000${i.toString(16).padStart(2, "0")}`);
    mockEditor(sidecar, [], { stored: { color: "#123abc", favoriteColors: full } });
    await ready();
    await waitFor(() => expect(barButton("Favourite colour #000007")).toBeInTheDocument());
    expect(barButton("Save colour as favourite")).toBeDisabled();
  });

  it("says so when favourites cannot be saved", async () => {
    mockEditor(sidecar, [], { stored: { color: "#123abc" }, fails: ["set_favorite_colors"] });
    await ready();
    await waitFor(() => expect(barButton("Save colour as favourite")).toBeEnabled());
    fireEvent.click(barButton("Save colour as favourite"));
    expect(await screen.findByText("Could not save favourites: the disk is full")).toBeInTheDocument();
  });

  describe("eyedropper", () => {
    function mockCanvas() {
      const context = {
        imageSmoothingEnabled: true,
        fillStyle: "",
        fillRect: vi.fn(),
        drawImage: vi.fn(),
        getImageData: vi.fn(() => ({ data: new Uint8ClampedArray([26, 43, 60, 255]) })),
      };
      canvas.spy = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(context as unknown as CanvasRenderingContext2D);
      return context;
    }
    const canvas: { spy: { mockRestore: () => void } | null } = { spy: null };

    afterEach(() => {
      canvas.spy?.mockRestore();
      canvas.spy = null;
    });

    const dropper = () => barButton("Pick colour from capture");
    const moveTo = (at: [number, number]) => {
      Object.assign(pointerAt, { x: at[0], y: at[1] });
      fireEvent.mouseMove(stage());
    };

    it("picks a colour from the capture with a loupe, then goes back to the tool", async () => {
      mockCanvas();
      const saved = mockEditor();
      await ready();
      fireEvent.click(toolButton("Rectangle"));
      fireEvent.click(dropper());
      expect(dropper()).toHaveAttribute("aria-pressed", "true");

      moveTo([120.4, 80.6]);
      expect(screen.getByTestId("overlay-loupe")).toBeInTheDocument();
      expect(screen.getByTestId("overlay-position")).toHaveTextContent("120, 80");
      moveTo([500, 80]);
      expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
      clickAt(500, 80);
      expect(dropper()).toHaveAttribute("aria-pressed", "true");

      clickAt(120, 80);
      expect(dropper()).toHaveAttribute("aria-pressed", "false");
      expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
      expect(toolButton("Rectangle")).toHaveAttribute("aria-pressed", "true");
      expect(screen.getByLabelText("Custom colour")).toHaveValue("#1a2b3c");
      expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);

      drag([20, 20], [80, 60]);
      await waitFor(() => expect(last(last(saved)?.shapes ?? [])).toMatchObject({ type: "rect", color: "#1a2b3c" }));
    });

    it("recolours the selected shape with the picked colour, keeping it selected", async () => {
      mockCanvas();
      const saved = mockEditor();
      await ready();
      select("t1");
      fireEvent.keyDown(window, { key: "i" });
      expect(dropper()).toHaveAttribute("aria-pressed", "true");

      clickAt(300, 150);
      await waitFor(() => expect(last(saved)?.shapes.find((shape) => shape.id === "t1")).toMatchObject({ color: "#1a2b3c" }));
      expect(toolButton("Select")).toHaveAttribute("aria-pressed", "true");
      expect(barButton("Delete")).toBeEnabled();
    });

    it("cancels on Esc, keeping the colour and the selection", async () => {
      mockCanvas();
      mockEditor();
      await ready();
      select("a1");
      fireEvent.keyDown(window, { key: "i" });
      moveTo([120, 80]);
      expect(screen.getByTestId("overlay-loupe")).toBeInTheDocument();

      fireEvent.keyDown(window, { key: "Escape" });
      expect(dropper()).toHaveAttribute("aria-pressed", "false");
      expect(screen.queryByTestId("overlay-loupe")).not.toBeInTheDocument();
      expect(barButton("Delete")).toBeEnabled();
      expect(barButton("Colour #e5484d")).toHaveAttribute("aria-pressed", "true");
      clickAt(120, 80);
      expect(screen.getByLabelText("Custom colour")).toHaveValue("#e5484d");
    });

    it("puts the eyedropper away when a tool is picked, or I is pressed again", async () => {
      mockEditor();
      await ready();
      fireEvent.keyDown(window, { key: "i" });
      expect(dropper()).toHaveAttribute("aria-pressed", "true");
      fireEvent.keyDown(window, { key: "i" });
      expect(dropper()).toHaveAttribute("aria-pressed", "false");
      fireEvent.click(dropper());
      fireEvent.click(toolButton("Arrow"));
      expect(dropper()).toHaveAttribute("aria-pressed", "false");
    });

    it("says so when the colour cannot be read, keeping the one before", async () => {
      mockEditor();
      await ready();
      fireEvent.click(dropper());
      clickAt(120, 80);
      expect(screen.getByText("Could not read the colour there.")).toBeInTheDocument();
      expect(dropper()).toHaveAttribute("aria-pressed", "false");
      expect(barButton("Colour #e5484d")).toHaveAttribute("aria-pressed", "true");
    });
  });

  it("keeps a just-drawn shape selected, so it can be restyled or deleted", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "r" });
    drag([10, 10], [80, 60]);
    expect(shapeIds()).toHaveLength(5);
    expect(barButton("Delete")).toBeEnabled();
    fireEvent.keyDown(window, { key: "4" });
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "rect", color: "#0090ff" }));
    fireEvent.keyDown(window, { key: "Delete" });
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
  });

  it("moves an existing shape instead of drawing when a drawing tool drags it", async () => {
    mockEditor();
    await ready();
    expect(document.querySelector('[data-id="t1"]')).toHaveAttribute("data-draggable", "true");
    Object.assign(pointerAt, { x: 20, y: 200 });
    fireEvent.mouseDown(shapeNode("t1"));
    Object.assign(pointerAt, { x: 120, y: 260 });
    fireEvent.mouseMove(stage());
    fireEvent.mouseUp(stage());
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    expect(barButton("Delete")).toBeEnabled();
    expect(anchors()).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);

    fireEvent.keyDown(window, { key: "c" });
    expect(document.querySelector('[data-id="t1"]')).toHaveAttribute("data-draggable", "false");
  });

  it("opens a tool wheel on right-click and picks a tool from it", async () => {
    mockEditor();
    await ready();
    const canvas = document.querySelector(".editor-canvas") as Element;
    expect(fireEvent.contextMenu(canvas, { clientX: 300, clientY: 200 })).toBe(false);
    const wheel = within(screen.getByRole("menu", { name: "Tools" }));
    expect(wheel.getAllByRole("menuitemradio")).toHaveLength(17);
    expect(wheel.getByRole("menuitemradio", { name: "Arrow" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(wheel.getByRole("menuitemradio", { name: "Spotlight" }));
    expect(screen.queryByRole("menu", { name: "Tools" })).not.toBeInTheDocument();
    expect(toolButton("Spotlight")).toHaveAttribute("aria-pressed", "true");
  });

  it("names the tool under the pointer in the middle of the wheel", async () => {
    mockEditor();
    await ready();
    fireEvent.contextMenu(stage());
    const name = () => document.querySelector(".wheel-name")?.textContent;
    expect(name()).toBe("ArrowA");
    fireEvent.mouseEnter(screen.getByRole("menuitemradio", { name: "Blur" }));
    expect(name()).toBe("BlurB");
  });

  it("closes the tool wheel on Escape or a click away", async () => {
    mockEditor();
    await ready();
    const canvas = document.querySelector(".editor-canvas") as Element;
    fireEvent.contextMenu(canvas, { clientX: 300, clientY: 200 });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "Tools" })).not.toBeInTheDocument();

    fireEvent.contextMenu(canvas, { clientX: 300, clientY: 200 });
    fireEvent.pointerDown(screen.getByRole("toolbar", { name: "Style and actions" }));
    expect(screen.queryByRole("menu", { name: "Tools" })).not.toBeInTheDocument();
    expect(toolButton("Arrow")).toHaveAttribute("aria-pressed", "true");
  });

  it("does not draw with the click on the canvas that closes the tool wheel", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "n" });
    const canvas = document.querySelector(".editor-canvas") as Element;
    fireEvent.contextMenu(canvas, { clientX: 300, clientY: 200 });
    Object.assign(pointerAt, { x: 150, y: 150 });
    fireEvent.pointerDown(stage());
    fireEvent.mouseDown(stage());
    fireEvent.mouseUp(stage());
    expect(screen.queryByRole("menu", { name: "Tools" })).not.toBeInTheDocument();
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);

    fireEvent.mouseDown(stage());
    fireEvent.mouseUp(stage());
    expect(shapeIds()).toHaveLength(5);
    await waitFor(() => expect(last(saved)?.shapes[4]).toMatchObject({ type: "step", x: 150, y: 150 }));
  });

  it("copies then closes the window on Ctrl+Enter", async () => {
    const calls: Call[] = [];
    mockWindows("editor-1");
    mockEditor(sidecar, calls);
    await ready();
    fireEvent.keyDown(window, { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(calls.map((call) => call.cmd)).toEqual(["editor_copy", "plugin:window|close"]));
    expect(bytes(calls[0].payload)).toEqual(Array.from(FLATTENED));
  });

  it("copies the capture's stored text from Copy text", async () => {
    const calls: Call[] = [];
    mockEditor(sidecar, calls, { shotText: { state: "read", text: "Invoice 2026-031" } });
    await ready();
    const bar = toolbar("Style and actions");
    const copyText = await bar.findByRole("button", { name: "Copy text" });

    fireEvent.click(copyText);

    await waitFor(() => expect(calls.map((call) => call.cmd)).toEqual(["library_copy_text"]));
    expect(calls[0].payload).toEqual({ id: SHOT_ID });
    expect(await screen.findByText("Copied 1 line of text.")).toBeInTheDocument();
  });

  it.each<[string, ShotText | undefined]>([
    ["not in the library", undefined],
    ["still waiting for OCR", { state: "waiting" }],
    ["OCR could not read", { state: "failed" }],
    ["without text", { state: "read", text: "  " }],
  ])("offers no Copy text for a capture %s", async (_, shotText) => {
    mockEditor(sidecar, [], { shotText });
    await ready();
    await waitFor(() => expect(barButton("Copy")).toBeInTheDocument());
    await pass(0);
    expect(screen.queryByRole("button", { name: "Copy text" })).not.toBeInTheDocument();
  });

  const wordLine = (text: string, y: number): OcrLine => {
    let x = 10;
    const words = text.split(" ").map((word) => {
      const box = { text: word, x, y, width: word.length * 10, height: 12 };
      x += box.width + 5;
      return box;
    });
    return { text, x: 10, y, width: x - 15, height: 12, words };
  };
  const PRIVATE_WORDS = [wordLine("Mail jane@example.com", 20), wordLine("Call +1 555 010 0199", 50)];
  const FACE = { x: 300, y: 100, width: 60, height: 70 };
  const privateToggle = () => barButton("Blur private details");
  const blurs = (doc?: Annotations) => (doc?.shapes ?? []).filter((shape) => shape.type === "blur");

  it("blurs every private detail and face as one undo step, and removes its blurs when turned off", async () => {
    const calls: Call[] = [];
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, calls, { words: PRIVATE_WORDS, faces: [FACE] });
    await ready();
    const toggle = privateToggle();
    expect(toggle).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(toggle);

    await waitFor(() => expect(blurs(last(saved))).toHaveLength(3));
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(blurs(last(saved))).toEqual([
      expect.objectContaining({ x: 50, y: 15, width: 170, height: 22 }),
      expect.objectContaining({ x: 50, y: 45, width: 145, height: 22 }),
      expect.objectContaining({ x: 275, y: 75, width: 110, height: 120 }),
    ]);
    expect(calls.map((call) => call.cmd).sort()).toEqual(["editor_faces", "editor_words"]);

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(0));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(3));

    fireEvent.click(toolButton("Blur"));
    drag([10, 200], [60, 240]);
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(4));
    fireEvent.click(toggle);
    await waitFor(() => expect(blurs(last(saved))).toEqual([expect.objectContaining({ x: 10, y: 200, width: 50, height: 40 })]));
    expect(toggle).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(toggle);
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(4));
    expect(calls.filter((call) => call.cmd === "editor_words")).toHaveLength(1);
  });

  it("shows Blur private details as off once Undo took its blurs away, and finds them again on the next click", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { faces: [{ x: 20, y: 20, width: 40, height: 40 }] });
    await ready();
    const toggle = barButton("Blur private details");
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-pressed", "true"));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    fireEvent.keyDown(window, { key: "y", ctrlKey: true });
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    fireEvent.click(toggle);
    await waitFor(() => expect(last(saved)?.shapes).toEqual([expect.objectContaining({ type: "blur" })]));
    expect(toggle).toHaveAttribute("aria-pressed", "true");
  });

  it("shows the toggle busy while finding, then notes when nothing was found", async () => {
    let answer: (lines: OcrLine[]) => void = () => {};
    const words = new Promise<OcrLine[]>((resolve) => (answer = resolve));
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { words });
    await ready();
    fireEvent.click(toolButton("Arrow"));
    fireEvent.click(privateToggle());

    await waitFor(() => expect(privateToggle()).toHaveAttribute("aria-busy", "true"));
    expect(privateToggle()).toBeDisabled();
    answer([wordLine("Order pineapple today", 20)]);

    expect(await screen.findByText("No private details found")).toBeInTheDocument();
    expect(privateToggle()).toHaveAttribute("aria-busy", "false");
    expect(privateToggle()).toBeEnabled();
    expect(privateToggle()).toHaveAttribute("aria-pressed", "false");
    expect(blurs(last(saved))).toHaveLength(0);
  });

  const annotateButton = () => barButton("Annotate with AI");
  const SUGGESTED: AnnotateOutcome = {
    state: "suggested",
    by: "Claude Code",
    skipped: 1,
    suggestions: [
      { kind: "rect", x: 20, y: 20, width: 100, height: 40 },
      { kind: "arrow", x1: 10, y1: 200, x2: 60, y2: 70 },
      { kind: "text", x: 10, y: 10, text: "Test it" },
    ],
  };
  const requestBox = () => screen.getByRole("textbox", { name: "Describe the markup" });
  const suggest = (request = "Mark it up") => {
    fireEvent.click(annotateButton());
    fireEvent.change(requestBox(), { target: { value: request } });
    fireEvent.click(barButton("Suggest"));
  };

  it("keeps the request while a provider is set up, previews suggestions, and applies them as one undo step", async () => {
    const calls: Call[] = [];
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, calls, { annotate: [{ state: "needsProvider" }, SUGGESTED] });
    await ready();
    suggest("Box the provider and point at Test connection");

    fireEvent.click(await screen.findByRole("button", { name: "Open AI integration" }));
    await waitFor(() => expect(calls).toContainEqual({ cmd: "hub_open", payload: { view: "ai-settings" } }));
    expect(requestBox()).toHaveValue("Box the provider and point at Test connection");

    fireEvent.click(barButton("Suggest"));
    expect(await screen.findByText("Claude Code suggested 3 shapes. 1 more could not be placed, so it was left out.")).toBeInTheDocument();
    expect(last(calls.filter((call) => call.cmd === "editor_annotate"))?.payload).toEqual({ instruction: "Box the provider and point at Test connection" });
    await pass(AUTOSAVE_DELAY_MS + 50);
    expect(saved).toHaveLength(0);
    expect(document.querySelector('[data-name~="ai-preview"]')).not.toBeNull();

    fireEvent.click(barButton("Apply 3 suggestions"));
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.type)).toEqual(["rect", "arrow", "text"]));
    expect(last(saved)?.shapes[0]).toEqual(expect.objectContaining({ x: 20, y: 20, width: 100, height: 40 }));
    expect(last(saved)?.shapes[2]).toEqual(expect.objectContaining({ text: "Test it" }));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(0));
  });

  it("applies suggestions through a cut made while they were on preview", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], {
      annotate: [
        {
          state: "suggested",
          by: "Codex",
          skipped: 0,
          suggestions: [
            { kind: "rect", x: 20, y: 100, width: 100, height: 40 },
            { kind: "arrow", x1: 10, y1: 200, x2: 60, y2: 90 },
          ],
        },
      ],
    });
    await ready();
    suggest();
    expect(await screen.findByRole("button", { name: "Apply 2 suggestions" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "x" });
    fireEvent.keyUp(window, { key: "x" });
    drag([50, 30], [300, 70]);
    await waitFor(() => expect(last(saved)?.cuts).toEqual([{ axis: "y", start: 30, end: 70, edge: "straight" }]));

    if (!screen.queryByRole("button", { name: "Apply 2 suggestions" })) fireEvent.click(annotateButton());
    fireEvent.click(barButton("Apply 2 suggestions"));
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(2));
    expect(last(saved)?.shapes[0]).toMatchObject({ type: "rect", x: 20, y: 60, width: 100, height: 40 });
    expect(last(saved)?.shapes[1]).toMatchObject({ type: "arrow", points: [10, 160, 60, 50] });
  });

  it("discards suggestions one by one or all at once", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { annotate: [SUGGESTED, SUGGESTED] });
    await ready();
    suggest();
    fireEvent.click(await screen.findByRole("button", { name: "Discard Arrow" }));
    fireEvent.click(barButton("Apply 2 suggestions"));
    await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.type)).toEqual(["rect", "text"]));

    fireEvent.click(barButton("Suggest"));
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    expect(screen.queryByRole("list", { name: "Suggestions" })).not.toBeInTheDocument();
    expect(last(saved)?.shapes).toHaveLength(2);
  });

  it("ignores an answer that comes after Cancel", async () => {
    let answer: (outcome: AnnotateOutcome) => void = () => {};
    const pending = new Promise<AnnotateOutcome>((resolve) => (answer = resolve));
    mockEditor({ version: 1, shapes: [], crop: null }, [], { annotate: [pending] });
    await ready();
    suggest();
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(await screen.findByText("Cancelled.")).toBeInTheDocument();
    await act(async () => answer(SUGGESTED));
    expect(screen.queryByRole("list", { name: "Suggestions" })).not.toBeInTheDocument();
    expect(barButton("Suggest")).toBeEnabled();
  });

  it("takes the request at once, and Ctrl+Enter in it suggests without copying or closing", async () => {
    const calls: Call[] = [];
    mockEditor(sidecar, calls, { annotate: [SUGGESTED] });
    await ready();
    fireEvent.click(annotateButton());
    expect(requestBox()).toHaveFocus();
    fireEvent.keyDown(requestBox(), { key: "Enter", ctrlKey: true });
    fireEvent.change(requestBox(), { target: { value: "Mark it up" } });
    fireEvent.keyDown(requestBox(), { key: "Enter", ctrlKey: true });
    expect(await screen.findByText(/^Claude Code suggested 3 shapes/)).toBeInTheDocument();
    const ran = calls.map(({ cmd }) => cmd);
    expect(ran.filter((cmd) => cmd === "editor_annotate")).toHaveLength(1);
    expect(ran).not.toContain("editor_copy");
    expect(ran).not.toContain("plugin:window|close");
  });

  it("says why Annotate with AI failed", async () => {
    mockEditor({ version: 1, shapes: [], crop: null }, [], { annotate: [new Error("the model's answer could not be used: no JSON")] });
    await ready();
    suggest();
    expect(await screen.findByText("Annotate with AI failed: the model's answer could not be used: no JSON")).toBeInTheDocument();
  });

  it("suggests on Ctrl+Enter, unless the request is empty", async () => {
    const calls: Call[] = [];
    mockWindows("editor-1");
    mockEditor({ version: 1, shapes: [], crop: null }, calls, { annotate: [{ state: "needsProvider" }], fails: ["hub_open"] });
    await ready();
    fireEvent.click(annotateButton());
    expect(barButton("Suggest")).toBeDisabled();
    fireEvent.change(requestBox(), { target: { value: "Mark it up" } });
    fireEvent.keyDown(requestBox(), { key: "Enter", ctrlKey: true });
    const settings = await screen.findByRole("button", { name: "Open AI integration" });
    expect(calls.filter((call) => call.cmd === "editor_annotate")).toHaveLength(1);

    fireEvent.click(settings);
    expect(await screen.findByText("Could not open Settings: the disk is full")).toBeInTheDocument();
  });

  it("still blurs private text when faces cannot be checked, and says so for longer than an ordinary message", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { words: PRIVATE_WORDS, faces: new Error("no face model") });
    await ready();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      fireEvent.click(privateToggle());
      const warning = "Blurred 2 private details. Faces weren't checked.";
      expect(await screen.findByText(warning)).toHaveAttribute("title", "no face model");
      act(() => void vi.advanceTimersByTime(10000));
      expect(screen.getByText(warning)).toBeInTheDocument();
      await waitFor(() => expect(blurs(last(saved))).toHaveLength(2));
      expect(privateToggle()).toHaveAttribute("aria-pressed", "true");
      fireEvent.click(privateToggle());
      expect(screen.queryByText(warning)).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("still blurs faces when the text cannot be read", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { words: new Error("no models"), faces: [FACE] });
    await ready();
    fireEvent.click(privateToggle());
    expect(await screen.findByText("Blurred 1 private detail. Text wasn't checked.")).toBeInTheDocument();
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(1));
  });

  it("says why Blur private details failed", async () => {
    mockEditor({ version: 1, shapes: [], crop: null }, [], { words: new Error("no models"), faces: new Error("no face model") });
    await ready();
    fireEvent.click(privateToggle());
    expect(await screen.findByText("Blur private details failed: no models")).toBeInTheDocument();
    expect(privateToggle()).toHaveAttribute("aria-pressed", "false");
  });

  it("blurs a clicked word and every other place it appears with the Blur tool, as one undo step", async () => {
    const lines = [wordLine("Order pineapple today", 20), wordLine("Pineapple, again", 60), wordLine("pineapples", 100)];
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], { words: lines });
    await ready();
    fireEvent.click(toolButton("Blur"));
    drag([100, 25], [100, 25]);

    await waitFor(() => expect(blurs(last(saved))).toHaveLength(2));
    expect(blurs(last(saved))).toEqual([
      expect.objectContaining({ x: 60, y: 15, width: 100, height: 22 }),
      expect.objectContaining({ x: 5, y: 55, width: 110, height: 22 }),
    ]);
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(0));

    drag([390, 290], [390, 290]);
    drag([200, 150], [260, 190]);
    await waitFor(() => expect(blurs(last(saved))).toEqual([expect.objectContaining({ x: 200, y: 150, width: 60, height: 40 })]));
  });

  it("says why blurring a word failed, and reads the words again on the next click", async () => {
    const words = { words: new Error("no models") as OcrLine[] | Error };
    const saved = mockEditor({ version: 1, shapes: [], crop: null }, [], words);
    await ready();
    fireEvent.click(toolButton("Blur"));
    clickAt(100, 25);
    expect(await screen.findByText("Blur word failed: no models")).toBeInTheDocument();
    words.words = [wordLine("Order pineapple today", 20)];
    clickAt(100, 25);
    await waitFor(() => expect(blurs(last(saved))).toHaveLength(1));
  });

  const backdropPanel = () => {
    fireEvent.click(barButton("Backdrop"));
    return within(screen.getByRole("dialog", { name: "Backdrop" }));
  };
  const fills = () => document.querySelectorAll('[data-name="backdrop-fill"]').length;

  it("saves a custom backdrop colour as it is picked, and undoes the pick in one step", async () => {
    const saved = mockEditor({ ...sidecar, backdrop: { fill: "ocean", padding: 40, radius: 12, shadow: true } });
    await ready();
    const colour = backdropPanel().getByLabelText("Custom backdrop colour");
    fireEvent.click(colour);
    fireEvent.change(colour, { target: { value: "#112233" } });
    fireEvent.change(colour, { target: { value: "#445566" } });
    fireEvent.pointerDown(stage());
    expect(screen.queryByRole("dialog", { name: "Backdrop" })).not.toBeInTheDocument();
    await waitFor(() => expect(last(saved)?.backdrop?.fill).toBe("#445566"));

    fireEvent.click(barButton("Undo"));
    await waitFor(() => expect(last(saved)?.backdrop?.fill).toBe("ocean"));
    expect(barButton("Undo")).toBeDisabled();
    expect(within(screen.queryByRole("dialog", { name: "Backdrop" }) ?? (backdropPanel(), screen.getByRole("dialog", { name: "Backdrop" }))).getByRole("button", { name: "Ocean gradient" })).toHaveAttribute("aria-pressed", "true");
  });

  it("undoes a custom shape colour in one step per visit to the picker", async () => {
    const box: Shape = { id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: 100, y: 100, width: 50, height: 40 };
    const saved = mockEditor({ version: 1, shapes: [box], crop: null });
    await ready();
    select("r");
    const colour = screen.getByLabelText("Custom colour");
    for (const picks of [["#111111", "#222222"], ["#333333", "#444444"]]) {
      fireEvent.click(colour);
      for (const value of picks) fireEvent.change(colour, { target: { value } });
    }
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ color: "#444444" }));
    fireEvent.click(barButton("Undo"));
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ color: "#222222" }));
    fireEvent.click(barButton("Undo"));
    await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ color: "#e5484d" }));
    expect(barButton("Undo")).toBeDisabled();
  });

  it("keeps a size typed in Resize when you click away, and drops it on Esc", async () => {
    const saved = mockEditor();
    await ready();
    const type = (value: string) => {
      fireEvent.click(barButton("Resize"));
      const width = screen.getByRole("spinbutton", { name: "Width" });
      width.focus();
      fireEvent.change(width, { target: { value } });
      return width;
    };
    type("200");
    fireEvent.pointerDown(barButton("Copy"));
    expect(screen.queryByRole("dialog", { name: "Resize" })).not.toBeInTheDocument();
    await waitFor(() => expect(last(saved)?.scale).toBe(0.5));
    fireEvent.click(barButton("Copy"));
    await waitFor(() => expect(last(flattened.calls)).toMatchObject({ scale: 0.5 }));
    fireEvent.keyDown(type("100"), { key: "Escape" });
    fireEvent.click(barButton("Copy"));
    await waitFor(() => expect(flattened.calls).toHaveLength(2));
    expect(last(flattened.calls)).toMatchObject({ scale: 0.5 });
  });

  it("finishes a drag released outside the canvas", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.click(toolButton("Rectangle"));
    Object.assign(pointerAt, { x: 100, y: 100 });
    fireEvent.mouseDown(stage(), { button: 0 });
    fireEvent.mouseMove(barButton("Copy"), { clientX: 180, clientY: 150 });
    fireEvent.mouseUp(document.body, { clientX: 200, clientY: 160 });
    await waitFor(() => expect(last(saved)?.shapes).toEqual([expect.objectContaining({ x: 100, y: 100, width: 80, height: 50 })]));
    fireEvent.mouseUp(document.body, { clientX: 10, clientY: 10 });
    expect(shapeIds()).toHaveLength(1);
  });

  it("answers shortcuts while a slider or the colour picker has the focus, but leaves it its own keys", async () => {
    const calls: Call[] = [];
    const box: Shape = { id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: 100, y: 100, width: 50, height: 40 };
    const stepped = steps();
    const saved = mockEditor({ version: 1, shapes: [box], crop: null }, calls, { steps: stepped });
    await ready();
    const colour = screen.getByLabelText("Custom colour");
    expect(fireEvent.keyDown(colour, { key: "ArrowLeft" })).toBe(true);
    select("r");
    expect(fireEvent.keyDown(colour, { key: "ArrowRight" })).toBe(true);
    expect(fireEvent.keyDown(colour, { key: " " })).toBe(true);
    await pass(1000);
    expect(saved).toEqual([]);
    expect(stepped.stepped).toEqual([]);
    fireEvent.keyDown(colour, { key: "c", ctrlKey: true });
    await waitFor(() => expect(calls.map((call) => call.cmd)).toContain("editor_copy"));
    fireEvent.keyDown(colour, { key: "Delete" });
    await waitFor(() => expect(last(saved)?.shapes).toEqual([]));
  });

  it("offers gradients, meshes and solids, with a 36pt corner by default", async () => {
    const saved = mockEditor();
    await ready();
    const panel = backdropPanel();
    expect(panel.getByRole("group", { name: "Gradients" })).toBeInTheDocument();
    expect(panel.getByRole("group", { name: "Mesh" })).toBeInTheDocument();
    expect(panel.getByRole("group", { name: "Solids" })).toBeInTheDocument();
    expect(panel.getByRole("slider", { name: "Shadow size" })).toBeDisabled();

    fireEvent.click(panel.getByRole("button", { name: "Bloom mesh" }));
    await waitFor(() => expect(last(saved)?.backdrop).toEqual({ fill: "mesh-bloom", padding: 64, radius: 36, radiusUnit: "pt", shadow: true }));
    expect(panel.getByRole("slider", { name: "Corner radius" })).toHaveValue("36");
    expect(panel.getByText("36pt")).toBeInTheDocument();
    expect(fills()).toBe(4);

    fireEvent.click(panel.getByRole("button", { name: "Flamingo gradient" }));
    await waitFor(() => expect(last(saved)?.backdrop?.fill).toBe("flamingo"));
    expect(fills()).toBe(1);
  });

  it("sizes and strengthens the shadow with its sliders", async () => {
    const saved = mockEditor({ ...sidecar, backdrop: { fill: "ocean", padding: 40, radius: 12, shadow: true } });
    await ready();
    const panel = backdropPanel();
    const size = panel.getByRole("slider", { name: "Shadow size" });
    const strength = panel.getByRole("slider", { name: "Shadow strength" });
    expect(size).toHaveValue("50");
    expect(strength).toHaveValue("35");

    fireEvent.change(size, { target: { value: "80" } });
    fireEvent.pointerUp(size);
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ shadowSize: 80 }));
    fireEvent.change(strength, { target: { value: "60" } });
    fireEvent.pointerUp(strength);
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ shadowSize: 80, shadowStrength: 60 }));

    fireEvent.click(panel.getByRole("checkbox", { name: "Shadow" }));
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ shadow: false }));
    expect(size).toBeDisabled();
  });

  it("balances a capture with an empty margin, in the preview and the pinned image", async () => {
    const calls: Call[] = [];
    const backdrop = { fill: "ocean", padding: 20, radius: 12, shadow: true };
    const saved = mockEditor({ ...sidecar, backdrop }, calls);
    await ready();
    const panel = backdropPanel();
    const balance = panel.getByRole("checkbox", { name: "Balance" });
    expect(balance).not.toBeChecked();
    expect(screen.getByText("Output 440×340")).toBeInTheDocument();

    fireEvent.click(balance);
    await waitFor(() => expect(last(saved)?.backdrop).toEqual({ ...backdrop, balance: true }));
    expect(balance).toBeChecked();
    expect(screen.getByText("Output 480×340")).toBeInTheDocument();

    fireEvent.click(barButton("Pin"));
    await waitFor(() => expect(calls.map((call) => call.cmd)).toContain("editor_pin"));
    expect(flattened.calls).toEqual([{ crop: null, backdrop: { ...backdrop, balance: true }, rotation: 0, flipX: false, flipY: false, scale: 1 }]);
    expect(flattened.options).toEqual([expect.objectContaining({ borders: MEASURED_BORDERS })]);

    fireEvent.click(balance);
    await waitFor(() => expect(last(saved)?.backdrop).toEqual(backdrop));
    expect(screen.getByText("Output 440×340")).toBeInTheDocument();
  });

  it("measures Balance's borders on the crop as it is turned and mirrored", async () => {
    const crop = { x: 10, y: 20, width: 200, height: 100 };
    const backdrop = { fill: "ocean", padding: 20, radius: 12, shadow: true, balance: true };
    mockEditor({ ...sidecar, crop, backdrop });
    await ready();
    const size = { width: 400, height: 300 };
    const measuredWith = () => last(flattened.measured)?.slice(1);
    await waitFor(() => expect(measuredWith()).toEqual([crop, size, { rotation: 0, flipX: false, flipY: false }]));
    expect(last(flattened.measured)?.[0]).toBeInstanceOf(LoadedImage);
    expect(screen.getByText("Output 280×140")).toBeInTheDocument();

    let count = flattened.measured.length;
    fireEvent.click(barButton("Rotate right"));
    await waitFor(() => expect(measuredWith()).toEqual([crop, size, { rotation: 90, flipX: false, flipY: false }]));
    expect(flattened.measured.length).toBeGreaterThan(count);
    expect(screen.getByText("Output 180×240")).toBeInTheDocument();

    count = flattened.measured.length;
    fireEvent.click(barButton("Flip horizontal"));
    await waitFor(() => expect(measuredWith()).toEqual([crop, size, { rotation: 90, flipX: true, flipY: false }]));
    expect(flattened.measured.length).toBeGreaterThan(count);
  });

  it("pads the output to the aspect ratio picked", async () => {
    const saved = mockEditor({ ...sidecar, backdrop: { fill: "ocean", padding: 64, radius: 12, shadow: true } });
    await ready();
    const panel = backdropPanel();
    const aspects = within(panel.getByRole("group", { name: "Aspect ratio" }));
    expect(aspects.getByRole("button", { name: "Auto" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText("Output 528×428")).toBeInTheDocument();

    fireEvent.click(aspects.getByRole("button", { name: "1:1" }));
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ aspect: "1:1" }));
    expect(screen.getByText("Output 528×528")).toBeInTheDocument();
    fireEvent.click(aspects.getByRole("button", { name: "16:9" }));
    expect(screen.getByText("Output 761×428")).toBeInTheDocument();
  });

  it("mixes a custom gradient from two colours and an angle", async () => {
    const saved = mockEditor();
    await ready();
    const panel = backdropPanel();
    expect(panel.queryByRole("slider", { name: "Angle" })).not.toBeInTheDocument();
    fireEvent.click(panel.getByRole("button", { name: "Custom gradient" }));
    await waitFor(() =>
      expect(last(saved)?.backdrop).toMatchObject({ fill: "custom", gradient: { from: "#4c8dff", to: "#ff6ac1", angle: 135 } }),
    );

    const start = panel.getByLabelText("Gradient start colour");
    fireEvent.change(start, { target: { value: "#00ff00" } });
    fireEvent.blur(start);
    await waitFor(() => expect(last(saved)?.backdrop?.gradient).toMatchObject({ from: "#00ff00" }));
    const angle = panel.getByRole("slider", { name: "Angle" });
    fireEvent.change(angle, { target: { value: "90" } });
    fireEvent.pointerUp(angle);
    await waitFor(() => expect(last(saved)?.backdrop?.gradient).toEqual({ from: "#00ff00", to: "#ff6ac1", angle: 90 }));
  });

  it("fills the backdrop with the blurred capture or nothing at all", async () => {
    const saved = mockEditor();
    await ready();
    const panel = backdropPanel();
    fireEvent.click(panel.getByRole("button", { name: "Blurred capture" }));
    await waitFor(() => expect(last(saved)?.backdrop?.fill).toBe("blur"));
    fireEvent.click(panel.getByRole("button", { name: "Transparent" }));
    await waitFor(() => expect(last(saved)?.backdrop?.fill).toBe("transparent"));
    expect(fills()).toBe(0);
  });

  it("fills the backdrop with a picked image, read through the editor", async () => {
    const calls: Call[] = [];
    const saved = mockEditor(sidecar, calls, { picked: "/home/me/Pictures/beach.jpg" });
    await ready();
    const panel = backdropPanel();
    fireEvent.click(panel.getByRole("button", { name: "Image" }));
    await waitFor(() => expect(last(saved)?.backdrop).toMatchObject({ fill: "image", image: "/home/me/Pictures/beach.jpg" }));
    await waitFor(() => expect(calls).toContainEqual({ cmd: "editor_backdrop_image", payload: { path: "/home/me/Pictures/beach.jpg" } }));
    await waitFor(() => expect(document.querySelector('[data-name="backdrop-image"]')).not.toBeNull());
  });

  it("keeps the backdrop when the image picker is cancelled", async () => {
    const saved = mockEditor(sidecar, [], { picked: null });
    await ready();
    const panel = backdropPanel();
    fireEvent.click(panel.getByRole("button", { name: "Image" }));
    await pass(AUTOSAVE_DELAY_MS + 100);
    expect(saved).toEqual([]);
  });

  it("remembers the last backdrop and starts new ones from it", async () => {
    const prefs: EditorPreferences[] = [];
    const remembered = { fill: "dusk", padding: 32, radius: 20, shadow: false, aspect: "4:3" as const };
    mockEditor(sidecar, [], { stored: { backdrop: remembered }, saved: prefs });
    await ready();
    const panel = backdropPanel();
    expect(panel.getByRole("slider", { name: "Padding" })).toHaveValue("32");

    fireEvent.click(panel.getByRole("button", { name: "Sunset gradient" }));
    await waitFor(() => expect(last(prefs)?.backdrop).toEqual({ ...remembered, fill: "sunset" }));
  });

  it("frames a capture opened for the first time with the last backdrop when asked to", async () => {
    const backdrop = { fill: "aurora", padding: 48, radius: 36, shadow: true };
    const saved = mockEditor(null, [], { stored: { autoBackdrop: true, backdrop } });
    await ready();
    await waitFor(() => expect(last(saved)?.backdrop).toEqual(backdrop));
    expect(screen.getByText("Output 496×396")).toBeInTheDocument();
    expect(barButton("Undo")).toBeDisabled();
  });

  it.each([
    ["a capture that already has annotations", sidecar, true],
    ["a new capture while auto-apply is off", null, false],
  ])("does not frame %s", async (_, annotations, autoBackdrop) => {
    const backdrop = { fill: "aurora", padding: 48, radius: 36, shadow: true };
    const saved = mockEditor(annotations, [], { stored: { ...(autoBackdrop ? { autoBackdrop } : {}), backdrop } });
    await ready();
    await pass(AUTOSAVE_DELAY_MS + 100);
    expect(saved).toEqual([]);
    expect(screen.queryByText(/^Output /)).not.toBeInTheDocument();
  });

  it("offers crop ratios with the Crop tool and reshapes the crop to the one picked", async () => {
    const saved = mockEditor({ ...sidecar, crop: { x: 0, y: 0, width: 320, height: 240 } });
    await ready();
    expect(screen.queryByRole("group", { name: "Crop ratio" })).not.toBeInTheDocument();

    fireEvent.click(toolButton("Crop"));
    const ratios = within(screen.getByRole("group", { name: "Crop ratio" }));
    expect(ratios.getAllByRole("button").map((button) => button.textContent)).toEqual(["Free", "Original", "16:9", "4:3", "1:1", "9:16"]);
    expect(ratios.getByRole("button", { name: "Free" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("group", { name: "Colour" })).not.toBeInTheDocument();

    fireEvent.click(ratios.getByRole("button", { name: "16:9" }));
    expect(ratios.getByRole("button", { name: "16:9" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText("Crop 320×180")).toBeInTheDocument();
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 30, width: 320, height: 180 }));

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(screen.getByText("Crop 320×240")).toBeInTheDocument();

    fireEvent.click(ratios.getByRole("button", { name: "Original" }));
    expect(screen.getByText("Crop 320×240")).toBeInTheDocument();
    expect(barButton("Redo")).toBeEnabled();

    fireEvent.click(ratios.getByRole("button", { name: "Free" }));
    expect(screen.getByText("Crop 320×240")).toBeInTheDocument();
    fireEvent.click(toolButton("Arrow"));
    expect(screen.queryByRole("group", { name: "Crop ratio" })).not.toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Colour" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reset crop" })).not.toBeInTheDocument();

    fireEvent.click(toolButton("Crop"));
    fireEvent.click(barButton("Reset crop"));
    expect(screen.queryByText(/^Crop /)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reset crop" })).not.toBeInTheDocument();
    await waitFor(() => expect(last(saved)?.crop).toBeNull());
  });

  it("holds a crop drag to the picked ratio, and Shift squares a Free crop", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Crop"));
    fireEvent.click(barButton("1:1"));
    drag([10, 10], [110, 60]);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 10, y: 10, width: 100, height: 100 }));

    fireEvent.click(barButton("16:9"));
    drag([0, 200], [400, 300]);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 200, width: 178, height: 100 }));

    fireEvent.click(barButton("Free"));
    drag([20, 20], [70, 120], { shiftKey: true });
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 20, y: 20, width: 100, height: 100 }));
    drag([0, 0], [50, 20]);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 0, width: 50, height: 20 }));
  });

  it("crops a turned capture as it shows", async () => {
    const saved = mockEditor({ ...sidecar, rotation: 90 });
    await ready();
    fireEvent.click(toolButton("Crop"));
    fireEvent.click(barButton("16:9"));
    drag([0, 0], [160, 10]);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 140, width: 90, height: 160 }));
    expect(screen.getByText("Crop 160×90")).toBeInTheDocument();
    expect(document.querySelector('[data-name="crop-box"]')).toHaveAttribute("data-draggable", "true");

    fireEvent.click(barButton("1:1"));
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 175, width: 90, height: 90 }));
    expect(screen.getByText("Crop 90×90")).toBeInTheDocument();
  });

  it("moves the crop on a plain press inside it, and draws over it with Ctrl", async () => {
    const saved = mockEditor({ ...sidecar, crop: { x: 0, y: 0, width: 320, height: 240 } });
    await ready();
    fireEvent.click(toolButton("Crop"));
    const cropBox = document.querySelector('[data-name="crop-box"]') as Element;

    Object.assign(pointerAt, { x: 10, y: 10 });
    fireEvent.mouseDown(cropBox);
    Object.assign(pointerAt, { x: 110, y: 60 });
    fireEvent.mouseMove(stage());
    fireEvent.mouseUp(stage());
    expect(screen.getByText("Crop 320×240")).toBeInTheDocument();
    expect(barButton("Undo")).toBeDisabled();

    Object.assign(pointerAt, { x: 10, y: 10 });
    fireEvent.mouseDown(cropBox, { ctrlKey: true });
    Object.assign(pointerAt, { x: 110, y: 60 });
    fireEvent.mouseMove(stage(), { ctrlKey: true });
    fireEvent.mouseUp(stage(), { ctrlKey: true });
    await waitFor(() => expect(last(saved)?.shapes).toHaveLength(5));
    expect(last(saved)?.shapes[4]).toMatchObject({ type: "rect", x: 10, y: 10, width: 100, height: 50 });
    expect(last(saved)?.crop).toEqual({ x: 0, y: 0, width: 320, height: 240 });
    expect(toolButton("Crop")).toHaveAttribute("aria-pressed", "true");

    Object.assign(pointerAt, { x: 10, y: 10 });
    fireEvent.mouseDown(cropBox, { altKey: true });
    Object.assign(pointerAt, { x: 110, y: 60 });
    fireEvent.mouseMove(stage(), { altKey: true });
    fireEvent.mouseUp(stage(), { altKey: true });
    expect(screen.getByText("Crop 320×240")).toBeInTheDocument();
    await pass(AUTOSAVE_DELAY_MS + 50);
    expect(last(saved)?.shapes).toHaveLength(5);
  });

  it("snaps a crop drag to the image borders, and crops without snapping while ⌥ is held", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Crop"));
    drag([3, 3], [397, 150]);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 0, width: 400, height: 150 }));

    drag([3, 3], [397, 150], { altKey: true });
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 3, y: 3, width: 394, height: 147 }));
    expect(last(saved)?.shapes).toHaveLength(4);
    expect(toolButton("Crop")).toHaveAttribute("aria-pressed", "true");
  });

  it("snaps a crop to the borders as the capture shows when it is turned 90°", async () => {
    const saved = mockEditor({ ...sidecar, rotation: 90 });
    await ready();
    fireEvent.click(toolButton("Crop"));
    drag([3, 3], [297, 396]);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 0, width: 400, height: 300 }));
    drag([3, 3], [297, 396], { altKey: true });
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 3, y: 3, width: 393, height: 294 }));
  });

  it("gives the crop move and resize handles with the Crop tool, corners only with a ratio", async () => {
    mockEditor({ ...sidecar, crop: { x: 0, y: 0, width: 320, height: 240 } });
    await ready();
    const cropBox = () => document.querySelector('[data-name="crop-box"]');
    const cropHandles = () => document.querySelector('[data-konva="Transformer"][data-name="crop-handles"]');
    expect(cropBox()).not.toBeInTheDocument();
    expect(cropHandles()).not.toBeInTheDocument();

    fireEvent.click(toolButton("Crop"));
    expect(cropBox()).toHaveAttribute("data-draggable", "true");
    expect(cropHandles()?.getAttribute("data-anchors")?.split(" ")).toContain("middle-left");

    fireEvent.click(barButton("4:3"));
    expect(cropHandles()?.getAttribute("data-anchors")?.split(" ")).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);

    fireEvent.click(toolButton("Arrow"));
    expect(cropHandles()).not.toBeInTheDocument();
    expect(cropBox()).not.toBeInTheDocument();
  });

  it("moves the crop by dragging it, held inside the capture and snapped to its borders, as one undo step", async () => {
    const saved = mockEditor({ ...sidecar, crop: { x: 100, y: 100, width: 200, height: 100 } });
    await ready();
    fireEvent.click(toolButton("Crop"));
    const dragTo = (x: number, y: number, keys: { altKey?: boolean } = {}) => {
      Object.assign(pointerAt, { x, y });
      const cropBox = document.querySelector('[data-name="crop-box"]') as Element;
      for (const type of ["drag", "dragend"]) fireEvent(cropBox, new MouseEvent(type, { bubbles: true, ...keys }));
    };
    dragTo(3, 40);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 0, y: 40, width: 200, height: 100 }));
    dragTo(3, 40, { altKey: true });
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 3, y: 40, width: 200, height: 100 }));
    dragTo(900, 900);
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 200, y: 200, width: 200, height: 100 }));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(last(saved)?.crop).toEqual({ x: 3, y: 40, width: 200, height: 100 }));
  });

  describe("callouts", () => {
    const withCallout: Annotations = {
      ...sidecar,
      shapes: [...sidecar.shapes, { id: "c1", type: "callout", color: "#e5484d", x: 100, y: 50, text: "Look", fontSize: 24, tail: { x: 40, y: 120 } }],
    };
    const callout = (saved: Annotations[]) => last(saved)?.shapes.find((shape) => shape.id === "c1");
    const type = (value: string) => {
      const input = screen.getByRole("textbox", { name: "Text" });
      fireEvent.change(input, { target: { value } });
      fireEvent.keyDown(input, { key: "Enter" });
    };

    it("points the tail where the drag starts and puts the bubble where it ends", async () => {
      const saved = mockEditor({ version: 1, shapes: [], crop: null });
      await ready();
      fireEvent.keyDown(window, { key: "k" });
      expect(toolButton("Callout")).toHaveAttribute("aria-pressed", "true");
      expect(barButton("Text size")).toHaveTextContent("30pt");
      expect(barButton("Text background")).toHaveAttribute("aria-pressed", "false");
      drag([60, 200], [150, 80]);
      expect(document.querySelector('[data-name="callout-preview"]')).toBeInTheDocument();
      type("Save here");
      await waitFor(() =>
        expect(last(saved)?.shapes[0]).toMatchObject({ type: "callout", x: 150, y: 80, text: "Save here", fontSize: 30, tail: { x: 60, y: 200 } }),
      );
      expect(last(saved)?.shapes[0]).not.toHaveProperty("background");
      expect(document.querySelector('[data-name="callout-preview"]')).not.toBeInTheDocument();
      expect(document.querySelector('[data-name="callout-bubble"]')).toBeInTheDocument();
      expect(document.querySelector('[data-text="Save here"]')).toBeInTheDocument();
      expect(handleAt("tail")).toEqual([60, 200]);
    });

    it("gives a plain click a tail below and left of the bubble", async () => {
      const saved = mockEditor({ version: 1, shapes: [], crop: null });
      await ready();
      fireEvent.keyDown(window, { key: "k" });
      drag([200, 100], [200, 100]);
      type("Note");
      await waitFor(() => expect(last(saved)?.shapes[0]).toMatchObject({ type: "callout", x: 200, y: 100, tail: { x: 170, y: 175 } }));
    });

    it("adds nothing when the text is left empty", async () => {
      mockEditor({ version: 1, shapes: [], crop: null });
      await ready();
      fireEvent.keyDown(window, { key: "k" });
      drag([60, 200], [150, 80]);
      type("  ");
      expect(screen.queryByRole("textbox", { name: "Text" })).not.toBeInTheDocument();
      expect(document.querySelector('[data-name="callout-bubble"]')).not.toBeInTheDocument();
      expect(document.querySelector('[data-name="callout-preview"]')).not.toBeInTheDocument();
      expect(shapeIds()).toEqual([]);
    });

    it("edits the text on double-click, and clearing it deletes the callout", async () => {
      const saved = mockEditor(withCallout);
      await ready();
      fireEvent.doubleClick(shapeNode("c1"));
      expect(screen.getByRole("textbox", { name: "Text" })).toHaveValue("Look");
      type("Look again");
      await waitFor(() => expect(callout(saved)).toMatchObject({ text: "Look again", x: 100, y: 50, tail: { x: 40, y: 120 } }));
      fireEvent.doubleClick(shapeNode("c1"));
      type("");
      await waitFor(() => expect(last(saved)?.shapes.map((shape) => shape.id)).not.toContain("c1"));
    });

    it("moves the tip from its handle as one undo step", async () => {
      const saved = mockEditor(withCallout);
      await ready();
      expect(lineHandle("tail")).toBeNull();
      select("c1");
      expect(handleAt("tail")).toEqual([40, 120]);
      dragHandle("tail", [10, 260]);
      await waitFor(() => expect(callout(saved)).toMatchObject({ x: 100, y: 50, tail: { x: 10, y: 260 } }));
      expect(handleAt("tail")).toEqual([10, 260]);
      fireEvent.click(barButton("Undo"));
      await waitFor(() => expect(callout(saved)).toMatchObject({ tail: { x: 40, y: 120 } }));
    });

    it("moves the bubble and tip together, the handle following the drag", async () => {
      const saved = mockEditor(withCallout);
      await ready();
      fireEvent.click(toolButton("Select"));
      const node = shapeNode("c1");
      fireEvent.mouseDown(node);
      Object.assign(pointerAt, { x: 130, y: 60 });
      fireEvent(node, new MouseEvent("drag", { bubbles: true }));
      expect(handleAt("tail")).toEqual([70, 130]);
      fireEvent(node, new MouseEvent("dragend", { bubbles: true }));
      await waitFor(() => expect(callout(saved)).toMatchObject({ x: 130, y: 60, tail: { x: 70, y: 130 } }));
    });

    it("restyles the selected callout: background, text size and colour, from the corners only", async () => {
      const saved = mockEditor(withCallout);
      await ready();
      select("c1");
      expect(anchors()).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);
      expect(barButton("Text size")).toHaveTextContent("24pt");
      fireEvent.click(barButton("Text background"));
      expect(barButton("Text background")).toHaveAttribute("aria-pressed", "true");
      await waitFor(() => expect(callout(saved)).toMatchObject({ background: true }));
      fireEvent.keyDown(window, { key: "]" });
      await waitFor(() => expect(callout(saved)).toMatchObject({ fontSize: 30 }));
      fireEvent.click(barButton("Colour #0090ff"));
      await waitFor(() => expect(callout(saved)).toMatchObject({ color: "#0090ff", tail: { x: 40, y: 120 } }));
    });
  });

  it("cuts out a dragged strip, closing the gap, and undoes and restores it", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.keyDown(window, { key: "x" });
    fireEvent.keyUp(window, { key: "x" });
    expect(toolButton("Cut out")).toHaveAttribute("aria-pressed", "true");
    expect(toolButton("Cut out")).toHaveAttribute("title", "Cut out (X)");
    expect(screen.queryByRole("group", { name: "Colour" })).not.toBeInTheDocument();
    const directions = within(screen.getByRole("group", { name: "Strip direction" }));
    expect(directions.getAllByRole("button").map((button) => button.textContent)).toEqual(["Horizontal", "Vertical"]);
    expect(directions.getByRole("button", { name: "Horizontal" })).toHaveAttribute("aria-pressed", "true");
    const edges = within(screen.getByRole("group", { name: "Cut edge" }));
    expect(edges.getAllByRole("button").map((button) => button.textContent)).toEqual(["Straight", "Zigzag", "Torn"]);
    expect(barButton("Restore strips")).toBeDisabled();

    drag([50, 30], [300, 70]);
    expect(document.querySelector('[data-name="cut-strip"]')).not.toBeInTheDocument();
    await waitFor(() => expect(last(saved)?.cuts).toEqual([{ axis: "y", start: 30, end: 70, edge: "straight" }]));
    expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["a1", "t1"]);
    expect(last(saved)?.shapes[0]).toMatchObject({ points: [10, 10, 100, 40] });
    expect(last(saved)?.shapes[1]).toMatchObject({ x: 20, y: 160 });
    expect(screen.getByText("400×260")).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(screen.getByText("400×300")).toBeInTheDocument();
    expect(shapeIds()).toEqual(["a1", "t1", "s1", "s2"]);
    fireEvent.keyDown(window, { key: "z", ctrlKey: true, shiftKey: true });
    expect(screen.getByText("400×260")).toBeInTheDocument();

    fireEvent.click(barButton("Restore strips"));
    await waitFor(() => expect(last(saved)).not.toHaveProperty("cuts"));
    expect(last(saved)?.shapes.map((shape) => shape.id)).toEqual(["a1", "t1"]);
    expect(last(saved)?.shapes[1]).toMatchObject({ y: 200 });
    expect(screen.getByText("400×300")).toBeInTheDocument();
    expect(barButton("Restore strips")).toBeDisabled();
  });

  it("does not cut out a strip that holds the whole crop, which would show what the crop hides", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: { x: 20, y: 40, width: 100, height: 20 } });
    await ready();
    fireEvent.click(toolButton("Cut out"));
    drag([50, 30], [300, 70]);
    expect(screen.getByText(/^Not cut: that strip holds all that the crop keeps/)).toBeInTheDocument();
    drag([50, 50], [300, 70]);
    await waitFor(() => expect(last(saved)).toMatchObject({ crop: { x: 20, y: 40, width: 100, height: 10 } }));
    expect(saved).toHaveLength(1);
  });

  it("shades the strip while it is dragged, as wide as the capture", async () => {
    mockEditor();
    await ready();
    fireEvent.click(toolButton("Cut out"));
    Object.assign(pointerAt, { x: 50, y: 100 });
    fireEvent.mouseDown(stage());
    Object.assign(pointerAt, { x: 60, y: 150 });
    fireEvent.mouseMove(stage());
    const strip = document.querySelector('[data-name="cut-strip"]');
    expect(strip).toHaveAttribute("data-x", "0");
    expect(strip).toHaveAttribute("data-y", "100");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(document.querySelector('[data-name="cut-strip"]')).not.toBeInTheDocument();
  });

  it("cuts a vertical strip with a torn edge, saving its pattern", async () => {
    const saved = mockEditor({ version: 1, shapes: [{ id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: 300, y: 10, width: 50, height: 50 }], crop: null });
    await ready();
    fireEvent.click(toolButton("Cut out"));
    fireEvent.click(barButton("Vertical"));
    fireEvent.click(barButton("Torn"));
    drag([100, 20], [200, 250]);
    await waitFor(() => expect(last(saved)?.cuts?.[0]).toMatchObject({ axis: "x", start: 100, end: 200, edge: "torn" }));
    expect(Number.isInteger(last(saved)?.cuts?.[0].seed)).toBe(true);
    expect(last(saved)?.shapes[0]).toMatchObject({ x: 208, width: 50 });
    expect(screen.getByText("308×300")).toBeInTheDocument();
  });

  it("cuts a turned capture as it shows", async () => {
    const saved = mockEditor({
      version: 1,
      shapes: [{ id: "r", type: "rect", color: "#e5484d", strokeWidth: 4, x: 200, y: 10, width: 50, height: 50 }],
      crop: null,
      rotation: 90,
    });
    await ready();
    fireEvent.click(toolButton("Cut out"));
    drag([10, 100], [290, 160]);
    await waitFor(() => expect(last(saved)?.cuts).toEqual([{ axis: "x", start: 100, end: 160, edge: "straight" }]));
    expect(last(saved)?.shapes[0]).toMatchObject({ x: 140, y: 10 });
    expect(last(saved)?.rotation).toBe(90);
  });

  it("cuts without snapping on ⌥-drag instead of drawing an arrow, and ignores a stray click or a strip at the edge", async () => {
    const saved = mockEditor();
    await ready();
    fireEvent.click(toolButton("Cut out"));
    drag([50, 100], [50, 101]);
    drag([50, 0], [50, 40]);
    expect(barButton("Undo")).toBeDisabled();

    drag([50, 100], [50, 150], { altKey: true });
    await waitFor(() => expect(last(saved)?.cuts).toEqual([{ axis: "y", start: 100, end: 150, edge: "straight" }]));
    expect(last(saved)?.shapes).toHaveLength(4);
    expect(toolButton("Cut out")).toHaveAttribute("aria-pressed", "true");
  });

  it("loads a capture's saved cuts and copies the joined image", async () => {
    mockEditor({ ...sidecar, cuts: [{ axis: "y", start: 100, end: 160, edge: "zigzag" }] });
    await ready();
    expect(screen.getByText("400×248")).toBeInTheDocument();
    fireEvent.click(barButton("Copy"));
    await waitFor(() => expect(flattened.options).toHaveLength(1));
    expect(flattened.options[0]).toMatchObject({ seeThrough: true });
  });

  describe("backdrop presets", () => {
    const ocean = { fill: "ocean", padding: 40, radius: 12, shadow: true };
    const sunset = { fill: "sunset", padding: 64, radius: 36, radiusUnit: "pt" as const, shadow: false, aspect: "16:9" as const };
    const saved = (id: string, name: string, backdrop: object) => ({ id, name, backdrop });

    it("saves the backdrop on show as a preset, then applies it again", async () => {
      const lists: BackdropPreset[][] = [];
      const sidecars = mockEditor({ ...sidecar, backdrop: ocean }, [], { presets: lists });
      await ready();
      const panel = backdropPanel();
      const row = within(panel.getByRole("group", { name: "Saved" }));
      expect(row.getAllByRole("button")).toHaveLength(1);
      expect(panel.queryByRole("textbox", { name: "Preset name" })).not.toBeInTheDocument();

      fireEvent.click(row.getByRole("button", { name: "Save as preset" }));
      await waitFor(() => expect(last(lists)).toEqual([{ id: expect.any(String), name: "Preset 1", backdrop: ocean }]));
      expect(row.getByRole("button", { name: "Preset 1" })).toHaveAttribute("aria-pressed", "true");
      expect(panel.getByRole("textbox", { name: "Preset name" })).toHaveValue("Preset 1");
      expect(panel.getByRole("button", { name: "Delete preset" })).toBeInTheDocument();

      fireEvent.click(panel.getByRole("button", { name: "Sunset gradient" }));
      await waitFor(() => expect(last(sidecars)?.backdrop?.fill).toBe("sunset"));
      expect(panel.queryByRole("textbox", { name: "Preset name" })).not.toBeInTheDocument();
      fireEvent.click(row.getByRole("button", { name: "Save as preset" }));
      await waitFor(() => expect(last(lists)?.map((preset) => preset.name)).toEqual(["Preset 1", "Preset 2"]));

      fireEvent.click(row.getByRole("button", { name: "Preset 1" }));
      await waitFor(() => expect(last(sidecars)?.backdrop).toEqual(ocean));
      expect(panel.getByRole("textbox", { name: "Preset name" })).toHaveValue("Preset 1");
      expect(row.getByRole("button", { name: "Preset 2" })).toHaveAttribute("aria-pressed", "false");
    });

    it("builds each change on the stored presets, so another window's presets are kept", async () => {
      const lists: BackdropPreset[][] = [];
      const prefs: PreferencesMock = { presets: lists };
      mockEditor({ ...sidecar, backdrop: ocean }, [], prefs);
      await ready();
      prefs.stored = { backdropPresets: [saved("other", "House", sunset)] };

      const panel = backdropPanel();
      await waitFor(() => expect(panel.getByRole("button", { name: "House" })).toBeInTheDocument());
      prefs.stored = { backdropPresets: [saved("other", "House", sunset), saved("late", "Docs", sunset)] };

      fireEvent.click(panel.getByRole("button", { name: "Save as preset" }));
      await waitFor(() =>
        expect(last(lists)).toEqual([
          saved("other", "House", sunset),
          saved("late", "Docs", sunset),
          { id: expect.any(String), name: "Preset 3", backdrop: ocean },
        ]),
      );
      await waitFor(() => expect(panel.getByRole("button", { name: "Docs" })).toBeInTheDocument());

      const name = panel.getByRole("textbox", { name: "Preset name" });
      fireEvent.change(name, { target: { value: "Ocean" } });
      await waitFor(() => expect(last(lists)?.map((preset) => preset.name)).toEqual(["House", "Docs", "Ocean"]));
      fireEvent.click(panel.getByRole("button", { name: "Delete preset" }));
      await waitFor(() => expect(last(lists)?.map((preset) => preset.name)).toEqual(["House", "Docs"]));
    });

    it("applies a preset saved in an earlier session, every setting included", async () => {
      const sidecars = mockEditor(sidecar, [], { stored: { backdropPresets: [saved("p1", "House", sunset)] } });
      await ready();
      const panel = backdropPanel();
      fireEvent.click(panel.getByRole("button", { name: "House" }));
      await waitFor(() => expect(last(sidecars)?.backdrop).toEqual(sunset));
      expect(screen.getByText("Output 761×428")).toBeInTheDocument();
    });

    it("keeps its own copy of an image fill", async () => {
      const calls: Call[] = [];
      const lists: BackdropPreset[][] = [];
      const image = { ...ocean, fill: "image", image: "/home/me/Pictures/beach.jpg" };
      const sidecars = mockEditor({ ...sidecar, backdrop: image }, calls, { presets: lists });
      await ready();
      const panel = backdropPanel();
      fireEvent.click(panel.getByRole("button", { name: "Save as preset" }));
      await waitFor(() => expect(last(lists)?.[0]?.backdrop).toEqual({ ...image, image: PRESET_COPY }));
      expect(calls).toContainEqual({ cmd: "save_backdrop_preset_image", payload: { path: "/home/me/Pictures/beach.jpg" } });
      await waitFor(() => expect(last(sidecars)?.backdrop).toEqual({ ...image, image: PRESET_COPY }));
      expect(panel.getByRole("textbox", { name: "Preset name" })).toHaveValue("Preset 1");
    });

    it("renames the preset in use, and puts a cleared name back", async () => {
      const lists: BackdropPreset[][] = [];
      mockEditor({ ...sidecar, backdrop: ocean }, [], {
        stored: { backdropPresets: [saved("p1", "Sunset", sunset), saved("p2", "Preset 2", ocean)] },
        presets: lists,
      });
      await ready();
      const panel = backdropPanel();
      const name = panel.getByRole("textbox", { name: "Preset name" });
      expect(name).toHaveValue("Preset 2");

      fireEvent.change(name, { target: { value: "Docs" } });
      await waitFor(() => expect(last(lists)?.map((preset) => preset.name)).toEqual(["Sunset", "Docs"]));
      expect(panel.getByRole("button", { name: "Docs" })).toHaveAttribute("aria-pressed", "true");

      fireEvent.change(name, { target: { value: "  " } });
      expect(lists).toHaveLength(1);
      fireEvent.blur(name);
      expect(name).toHaveValue("Docs");
    });

    it("deletes the preset in use and keeps the backdrop", async () => {
      const lists: BackdropPreset[][] = [];
      const sidecars = mockEditor({ ...sidecar, backdrop: ocean }, [], {
        stored: { backdropPresets: [saved("p1", "Sunset", sunset), saved("p2", "Ocean", ocean)] },
        presets: lists,
      });
      await ready();
      const panel = backdropPanel();
      fireEvent.click(panel.getByRole("button", { name: "Delete preset" }));
      await waitFor(() => expect(last(lists)).toEqual([saved("p1", "Sunset", sunset)]));
      expect(panel.queryByRole("button", { name: "Ocean" })).not.toBeInTheDocument();
      expect(panel.queryByRole("textbox", { name: "Preset name" })).not.toBeInTheDocument();
      await pass(AUTOSAVE_DELAY_MS + 100);
      expect(sidecars).toEqual([]);
    });

    it("hides Save as preset once 24 are saved", async () => {
      const full = Array.from({ length: 24 }, (_, i) => saved(`p${i}`, `Preset ${i + 1}`, ocean));
      mockEditor({ ...sidecar, backdrop: ocean }, [], { stored: { backdropPresets: full } });
      await ready();
      const panel = backdropPanel();
      expect(within(panel.getByRole("group", { name: "Saved" })).getAllByRole("button")).toHaveLength(24);
      expect(panel.queryByRole("button", { name: "Save as preset" })).not.toBeInTheDocument();
    });

    it("hides the saved presets when settings could not be read", async () => {
      mockEditor({ ...sidecar, backdrop: ocean }, [], { stored: new Error("unreadable") });
      await ready();
      expect(backdropPanel().queryByRole("group", { name: "Saved" })).not.toBeInTheDocument();
    });

    it("says so when a preset, or its copy of the image, cannot be saved", async () => {
      const lists: BackdropPreset[][] = [];
      const fails = ["set_backdrop_presets"];
      const image = { ...ocean, fill: "image", image: "/home/me/Pictures/beach.jpg" };
      const sidecars = mockEditor({ ...sidecar, backdrop: image }, [], { presets: lists, fails });
      await ready();
      const panel = backdropPanel();
      fails.push("save_backdrop_preset_image");
      fireEvent.click(panel.getByRole("button", { name: "Save as preset" }));
      expect(await screen.findByText("Could not save the preset: the disk is full")).toBeInTheDocument();
      expect(panel.queryByRole("textbox", { name: "Preset name" })).not.toBeInTheDocument();

      fails.pop();
      fireEvent.click(panel.getByRole("button", { name: "Save as preset" }));
      expect(await screen.findByText("Could not save presets: the disk is full")).toBeInTheDocument();
      expect(lists).toEqual([]);
      expect(sidecars.every((doc) => doc.shapes.length === sidecar.shapes.length)).toBe(true);
    });
  });
});

describe("stamps", () => {
  const pickStamp = (name: string) => {
    fireEvent.click(barButton("Choose stamp"));
    fireEvent.click(within(screen.getByRole("dialog", { name: "Stamps" })).getByRole("button", { name }));
  };
  const transformer = () => document.querySelector('[data-konva="Transformer"]') as Element;
  const stampOf = (saved: Annotations[], id?: string) =>
    last(saved)?.shapes.find((shape) => shape.type === "stamp" && (id === undefined || shape.id === id));

  it("places the picked stamp centred on a click with G, and keeps it selected", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.keyDown(window, { key: "g" });
    fireEvent.keyUp(window, { key: "g" });
    expect(toolButton("Stamp")).toHaveAttribute("aria-pressed", "true");
    expect(toolButton("Stamp")).toHaveAttribute("title", "Stamp (G)");
    expect(barButton("Stamp size")).toHaveTextContent("48pt");
    pickStamp("Star");
    expect(barButton("Choose stamp")).toHaveAttribute("title", "Stamp: Star");
    clickAt(200, 150);
    await waitFor(() => expect(stampOf(saved)).toMatchObject({ type: "stamp", name: "star", x: 200, y: 150, size: 48, color: "#e5484d" }));
    expect(barButton("Delete")).toBeEnabled();
    expect(anchors()).toEqual(["top-left", "top-right", "bottom-left", "bottom-right"]);
    expect(transformer()).toHaveAttribute("data-rotate-enabled", "true");
    expect(transformer()).toHaveAttribute("data-keep-ratio", "true");
    fireEvent.keyDown(window, { key: "]" });
    await waitFor(() => expect(stampOf(saved)).toMatchObject({ size: 64 }));
  });

  it("recolours icons, and hides the colours for emoji", async () => {
    const saved = mockEditor({ version: 1, shapes: [{ id: "c1", type: "stamp", name: "check", x: 50, y: 60, size: 48, color: "#e5484d" }], crop: null });
    await ready();
    select("c1");
    expect(barButton("Choose stamp")).toHaveAttribute("title", "Stamp: Check mark");
    fireEvent.click(barButton("Colour #0090ff"));
    await waitFor(() => expect(stampOf(saved, "c1")).toMatchObject({ name: "check", color: "#0090ff" }));
    expect(document.querySelector('[data-id="c1"] [data-konva="Path"][data-stroke="#0090ff"]')).toBeInTheDocument();

    pickStamp("Thumbs up emoji");
    await waitFor(() => expect(stampOf(saved, "c1")).toMatchObject({ name: "emoji-1f44d", size: 48 }));
    expect(stampOf(saved, "c1")).not.toHaveProperty("color");
    expect(screen.queryByRole("button", { name: "Colour #0090ff" })).not.toBeInTheDocument();
    await waitFor(() => expect(document.querySelector('[data-id="c1"] [data-konva="Image"]')).toBeInTheDocument());

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(stampOf(saved, "c1")).toMatchObject({ name: "check", color: "#0090ff" }));
  });

  it("saves a stamp's rotation from the rotate handle, snapping to 15° while Shift is held", async () => {
    const saved = mockEditor({ version: 1, shapes: [{ id: "c1", type: "stamp", name: "check", x: 50, y: 60, size: 48, color: "#e5484d" }], crop: null });
    await ready();
    select("c1");
    expect(transformer()).toHaveAttribute("data-rotation-snaps", "0");
    fireEvent.keyDown(window, { key: "Shift" });
    expect(transformer()).toHaveAttribute("data-rotation-snaps", "24");
    fireEvent.keyUp(window, { key: "Shift" });
    expect(transformer()).toHaveAttribute("data-rotation-snaps", "0");

    Object.assign(transformTo, { x: 50, y: 60, scaleX: 1, scaleY: 1, rotation: 30 });
    fireEvent.transitionEnd(shapeNode("c1"));
    await waitFor(() => expect(stampOf(saved, "c1")).toMatchObject({ rotation: 30, size: 48 }));
    expect(document.querySelector('[data-id="c1"]')).toHaveAttribute("data-rotation", "30");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(transformer()).toHaveAttribute("data-rotate-enabled", "false");
  });

  it("asks for a blank keycap's label, and edits it on a double-click", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.keyDown(window, { key: "g" });
    fireEvent.keyUp(window, { key: "g" });
    pickStamp("Blank key");
    clickAt(120, 80);
    const box = screen.getByRole("textbox", { name: "Text" });
    fireEvent.change(box, { target: { value: "F5" } });
    for (const key of ["Enter", "Escape"]) {
      fireEvent.keyDown(box, { key, isComposing: true, keyCode: 229 });
      fireEvent.keyDown(box, { key, keyCode: 229 });
    }
    expect(box).toHaveValue("F5");
    expect(box).toBeInTheDocument();
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(stampOf(saved)).toMatchObject({ name: "keycap", label: "F5", x: 120, y: 80, color: "#e5484d" }));
    expect(barButton("Delete")).toBeEnabled();
    const id = stampOf(saved)!.id;
    expect(document.querySelector(`[data-id="${id}"] [data-text="F5"]`)).toBeInTheDocument();

    fireEvent.doubleClick(shapeNode(id));
    const edit = screen.getByRole("textbox", { name: "Text" });
    expect(edit).toHaveValue("F5");
    fireEvent.change(edit, { target: { value: "Esc" } });
    fireEvent.keyDown(edit, { key: "Enter" });
    await waitFor(() => expect(stampOf(saved, id)).toMatchObject({ label: "Esc" }));

    fireEvent.doubleClick(shapeNode(id));
    fireEvent.change(screen.getByRole("textbox", { name: "Text" }), { target: { value: " " } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Text" }), { key: "Enter" });
    await waitFor(() => expect(last(saved)?.shapes).toEqual([]));
  });

  it("places a keycap preset straight away, and drops a blank one left empty", async () => {
    const saved = mockEditor({ version: 1, shapes: [], crop: null });
    await ready();
    fireEvent.keyDown(window, { key: "g" });
    fireEvent.keyUp(window, { key: "g" });
    pickStamp("Blank key");
    clickAt(10, 10);
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Text" }), { key: "Enter" });
    expect(screen.queryByRole("textbox", { name: "Text" })).not.toBeInTheDocument();

    pickStamp("Ctrl key");
    clickAt(60, 40);
    await waitFor(() => expect(last(saved)?.shapes).toEqual([expect.objectContaining({ name: "keycap", label: "Ctrl", x: 60, y: 40 })]));
  });

  it("remembers the last-picked stamp with the editor preferences", async () => {
    const stored: EditorPreferences[] = [];
    mockEditor(sidecar, [], { stored: { tool: "stamp", stamp: "emoji-1f525" }, saved: stored });
    await ready();
    await waitFor(() => expect(toolButton("Stamp")).toHaveAttribute("aria-pressed", "true"));
    expect(barButton("Choose stamp")).toHaveAttribute("title", "Stamp: Fire emoji");
    expect(screen.queryByRole("button", { name: "Colour #0090ff" })).not.toBeInTheDocument();
    pickStamp("Warning");
    await waitFor(() => expect(last(stored)).toMatchObject({ stamp: "warning", tool: "stamp" }));
  });
});
