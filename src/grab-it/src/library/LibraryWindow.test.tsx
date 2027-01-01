/// <reference types="node" />

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { PointerEventsCheckLevel, type UserEvent } from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { mockWindows } from "@tauri-apps/api/mocks";
import { DEFAULT_AI_PREFERENCES, type Removal } from "../settings/api";
import { beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import LibraryWindow from "./LibraryWindow";
import type { SearchQuery_Deserialize, Settings_Serialize } from "../app/bindings";
import { pass, fakeTimersInEachTest } from "../test/fakeTimers";
import { mockCommands, type CommandCall, type CommandHandlers } from "../test/mockCommands";
import { testSettings } from "../test/settingsFixture";

vi.mock("@tauri-apps/api/path", async () => {
  const { posix } = await import("node:path");
  return { join: posix.join, dirname: posix.dirname };
});

vi.mock("../editor/renderCapture", () => ({ renderCapture: vi.fn(async () => new Uint8Array([137, 80, 78, 71, 1])) }));
import { DETAILS_WIDTH } from "./detailsWidth";
import { resetThumbnails } from "./thumbnails";
import {
  AI_STATUS_EVENT,
  LIBRARY_CHANGED_EVENT,
  LIBRARY_CLEANED_EVENT,
  CLEANUP_DONE_EVENT,
  CLEANUP_PROGRESS_EVENT,
  OCR_STATUS_EVENT,
  PAGE_SIZE,
  SEARCH_DEBOUNCE_MS,
  type AiStatus,
  type Cleaned,
  type LibraryStorage,
  type MatchField,
  type OcrStatus,
  type Unopened,
  type SearchHit,
  type SearchQuery,
  type Shot,
} from "./api";

function shot(id: number, overrides: Partial<Shot> = {}): Shot {
  return {
    id,
    path: `/home/me/Pictures/Grab-it/originals/Grab-it ${id}.png`,
    fileName: `Grab-it ${id}.png`,
    thumbPath: `/home/me/Pictures/Grab-it/thumbs/Grab-it ${id}.png`,
    capturedAt: Date.UTC(2026, 2, 7, 9, 0, id),
    mode: "region",
    app: "firefox",
    windowTitle: "Docs",
    width: 800,
    height: 600,
    tags: [],
    notes: "",
    aiDescription: null,
    aiCategory: null,
    aiTags: [],
    aiWaiting: false,
    kind: "image",
    durationMs: null,
    bytes: null,
    keep: false,
    editedAt: null,
    thumbStale: false,
    ...overrides,
  };
}

function recording(id: number, overrides: Partial<Shot> = {}): Shot {
  const ext = overrides.kind === "gif" ? "gif" : "mp4";
  return shot(id, {
    kind: "video",
    path: `/home/me/Pictures/Grab-it/recordings/Grab-it ${id}.${ext}`,
    fileName: `Grab-it ${id}.${ext}`,
    thumbPath: `/home/me/Pictures/Grab-it/recordings/thumbs/Grab-it ${id}.png`,
    mode: null,
    app: null,
    windowTitle: null,
    width: 1920,
    height: 1080,
    durationMs: 46_000,
    bytes: 10_800_000,
    ...overrides,
  });
}

function settings(backend: Backend): Settings_Serialize {
  return testSettings({
    lastExportFolder: backend.lastExportFolder,
    retention: { image: null, gif: null, video: null, removal: backend.removal ?? "trash" },
    ai: {
      ...DEFAULT_AI_PREFERENCES,
      enabled: backend.aiEnabled ?? backend.aiNotice,
      provider: backend.aiProvider === undefined ? "claudeCode" : backend.aiProvider,
      noticePending: backend.aiNotice,
    },
  });
}

interface Backend {
  shots: Shot[];
  calls: CommandCall[];
  fail?: string;
  ocr: Record<number, string>;
  unread?: Record<number, string>;
  ocrStatus: OcrStatus;
  unopened?: Unopened;
  aiStatus: AiStatus;
  aiNotice: boolean;
  aiEnabled?: boolean;
  aiProvider?: "claudeCode" | "codex" | null;
  disk?: { free: number; total: number } | null;
  storageFails?: boolean;
  unproven?: number;
  due?: Partial<Record<"image" | "gif" | "video", { count: number; bytes: number }>>;
  removal?: Removal;
  pageSize?: number;
  holdList?: Promise<void>;
  holdNotes?: Promise<void>;
  openWith?: boolean;
  lastExportFolder?: string;
  saveAs?: string | null;
  openFolder?: string | null;
  failIds?: Record<string, number[]>;
  failed?: number;
  cleanUp?: (removal: Removal) => Promise<Cleaned> | Cleaned;
}

function search(backend: Backend, query: SearchQuery_Deserialize): SearchHit[] {
  const words = (query.text ?? "").toLowerCase().split(/\s+/).filter(Boolean);
  const hits: SearchHit[] = [];
  for (const item of [...backend.shots].sort((a, b) => b.capturedAt - a.capturedAt)) {
    if (query.app && item.app !== query.app) continue;
    if (query.tag && ![...item.tags, ...item.aiTags].some((tag) => tag.toLowerCase() === query.tag?.toLowerCase()))
      continue;
    if (query.category && item.aiCategory !== query.category) continue;
    const recorded = item.kind === "video" || item.kind === "gif";
    if (query.kind === "recording" && !recorded) continue;
    if (query.kind === "image" && recorded) continue;
    if (query.from != null && item.capturedAt < query.from) continue;
    if (query.to != null && item.capturedAt >= query.to) continue;
    const fields: [MatchField, string][] = [
      ["text", backend.ocr[item.id] ?? ""],
      ["tags", item.tags.join(" ")],
      ["notes", item.notes],
      ["app", item.app ?? ""],
      ["windowTitle", item.windowTitle ?? ""],
      ["description", item.aiDescription ?? ""],
    ];
    const tokens = fields.map(([, value]) => value.toLowerCase().split(/\W+/));
    if (!words.every((word) => tokens.some((list) => list.some((token) => token.startsWith(word))))) continue;
    if (words.length === 0) {
      hits.push({ shot: item, field: null, snippet: [] });
      continue;
    }
    const index = tokens.findIndex((list) => list.some((token) => token.startsWith(words[0])));
    const [field, value] = fields[index];
    const snippet = value.split(/(\W+)/).map((part) => ({
      text: part,
      hit: words.some((word) => part.toLowerCase().startsWith(word)),
    }));
    hits.push({ shot: item, field, snippet });
  }
  return hits;
}

function mockBackend(shots: Shot[]): Backend {
  const backend: Backend = {
    shots,
    calls: [],
    ocr: {},
    ocrStatus: { state: "idle" },
    aiStatus: { state: "idle", done: 0, total: 0, error: null, provider: "claudeCode", current: null },
    aiNotice: false,
    aiProvider: "claudeCode",
  };
  const find = (id: number) => {
    const found = backend.shots.find((item) => item.id === id);
    if (!found) throw `no capture with id ${id}`;
    return found;
  };
  const check = (cmd: string, payload: unknown) => {
    if (backend.fail) throw backend.fail;
    const id = (payload as { id?: number } | undefined)?.id;
    if (id !== undefined && backend.failIds?.[cmd]?.includes(id)) throw `could not reach shot ${id}`;
  };
  const update = (updated: Shot) => {
    backend.shots = backend.shots.map((item) => (item.id === updated.id ? updated : item));
    return updated;
  };
  const pageOf = (limit: number) => Math.min(limit, backend.pageSize ?? limit);
  const opened = ({ id }: { id: number }) => {
    find(id);
    return null;
  };
  const handlers: CommandHandlers = {
    library_list: ({ offset, limit }) => {
      const sorted = [...backend.shots].sort((a, b) => b.capturedAt - a.capturedAt);
      const page = { shots: sorted.slice(offset, offset + pageOf(limit)), offset, total: sorted.length };
      return backend.holdList ? backend.holdList.then(() => page) : page;
    },
    library_thumbnail: () => new Uint8Array([137, 80, 78, 71]).buffer,
    library_storage: () => {
      if (backend.storageFails) throw new Error("unexpected command library_storage");
      const usage = (kind: string) => {
        const items = backend.shots.filter((item) => (item.kind ?? "image") === kind);
        return { count: items.length, bytes: items.reduce((sum, item) => sum + (item.bytes ?? 0), 0) };
      };
      const none = { count: 0, bytes: 0 };
      const due = backend.due && {
        image: backend.due.image ?? none,
        gif: backend.due.gif ?? none,
        video: backend.due.video ?? none,
      };
      return {
        image: usage("image"),
        gif: usage("gif"),
        video: usage("video"),
        disk: backend.disk ?? null,
        failed: backend.failed ?? 0,
        unproven: backend.unproven ?? 0,
        ...(due ? { due } : {}),
      } as LibraryStorage;
    },
    library_clean_up: ({ removal, confirmed }) => {
      const due = Object.values(backend.due ?? {});
      const count = due.reduce((sum, kind) => sum + kind.count, 0);
      const bytes = due.reduce((sum, kind) => sum + kind.bytes, 0);
      if (count > confirmed.count || bytes > confirmed.bytes) {
        throw `More is due now than when you confirmed: ${count} items. Check what Clean up removes and confirm again.`;
      }
      return backend.cleanUp ? backend.cleanUp(removal) : { count: 0, bytes: 0, failed: 0 };
    },
    library_stop_clean_up: () => undefined,
    library_set_tags: ({ id, tags }) => update({ ...find(id), tags }),
    library_set_notes: async ({ id, notes }) => {
      await backend.holdNotes;
      return update({ ...find(id), notes });
    },
    library_note_typing: () => undefined,
    library_set_keep: ({ id, keep }) => update({ ...find(id), keep }),
    library_delete: ({ id }) => {
      find(id);
      backend.shots = backend.shots.filter((item) => item.id !== id);
      return null;
    },
    library_trash: ({ id }) => {
      find(id);
      backend.shots = backend.shots.filter((item) => item.id !== id);
      return null;
    },
    library_rename: ({ id, name }) => {
      const current = find(id);
      const extension = current.fileName.slice(current.fileName.lastIndexOf("."));
      const fileName = `${name.trim()}${extension}`;
      if (backend.shots.some((item) => item.id !== current.id && item.fileName === fileName)) {
        throw `There is already a file called ${fileName}.`;
      }
      const folder = current.path.slice(0, current.path.lastIndexOf("/") + 1);
      return update({ ...current, fileName, path: `${folder}${fileName}` });
    },
    library_duplicate: ({ id }) => {
      const current = find(id);
      const dot = current.fileName.lastIndexOf(".");
      const fileName = `${current.fileName.slice(0, dot)} copy${current.fileName.slice(dot)}`;
      const folder = current.path.slice(0, current.path.lastIndexOf("/") + 1);
      const copy = {
        ...current,
        id: Math.max(...backend.shots.map((item) => item.id)) + 1,
        fileName,
        path: `${folder}${fileName}`,
        keep: false,
      };
      backend.shots = [...backend.shots, copy];
      return copy;
    },
    library_open_with_supported: () => backend.openWith ?? false,
    library_text: ({ id }) => {
      find(id);
      if (backend.unread && id in backend.unread) return { state: "waiting" };
      return { state: "read", text: backend.ocr[id] ?? "" };
    },
    library_copy_text: ({ id }) => {
      find(id);
      if (backend.unread && id in backend.unread) {
        backend.ocr[id] = backend.unread[id];
        delete backend.unread[id];
      }
      const text = backend.ocr[id] ?? "";
      if (!text.trim()) throw "No text found in this capture.";
      return text;
    },
    library_image: ({ id }) => {
      find(id);
      return new Uint8Array([137, 80, 78, 71]).buffer;
    },
    library_annotations: ({ id }) => {
      find(id);
      return { annotations: { version: 1, shapes: [] }, scaleFactor: 2, pointer: null, showPointer: false, editedAt: 5_000 };
    },
    editor_copy: () => null,
    editor_pin: () => null,
    library_save_thumbnail: () => null,
    library_open: opened,
    library_copy: opened,
    library_pin: opened,
    library_play: opened,
    library_reveal: opened,
    library_open_folder: opened,
    library_open_external: opened,
    library_open_with: opened,
    library_copy_path: ({ id }) => find(id).path,
    library_copy_file: opened,
    library_export: ({ id, target }) => {
      find(id);
      return target;
    },
    library_search: ({ query, offset, limit }) => {
      const hits = search(backend, query);
      return { hits: hits.slice(offset, offset + pageOf(limit)), offset, total: hits.length };
    },
    library_filter_options: () => ({
      apps: [...new Set(backend.shots.map((item) => item.app).filter((app): app is string => !!app))].sort(),
      tags: [...new Set(backend.shots.flatMap((item) => [...item.tags, ...item.aiTags]))].sort(),
      categories: [
        ...new Set(backend.shots.map((item) => item.aiCategory).filter((found): found is string => !!found)),
      ].sort(),
    }),
    ocr_status: () => backend.ocrStatus,
    library_unopened: () => backend.unopened ?? null,
    ai_status: () => backend.aiStatus,
    ai_redescribe: opened,
    ai_cancel: () => null,
    library_remove_ai_tag: ({ id, tag }) => {
      const current = find(id);
      const lower = tag.toLowerCase();
      return update({ ...current, aiTags: current.aiTags.filter((item) => item.toLowerCase() !== lower) });
    },
    ai_clear: ({ id }) => {
      update({ ...find(id), aiDescription: null, aiCategory: null, aiTags: [] });
      return null;
    },
    open_target: () => null,
    get_settings: () => settings(backend),
    set_last_export_folder: ({ folder }) => {
      backend.lastExportFolder = folder;
      return settings(backend);
    },
    dismiss_ai_notice: () => {
      backend.aiNotice = false;
      return settings(backend);
    },
  };
  const guarded: Record<string, (payload: unknown) => unknown> = {};
  for (const [cmd, handler] of Object.entries(handlers) as [string, (payload: unknown) => unknown][]) {
    guarded[cmd] = (payload) => {
      check(cmd, payload);
      return handler(payload);
    };
  }
  backend.calls = mockCommands(guarded as CommandHandlers, {
    shouldMockEvents: true,
    otherwise: (cmd, payload) => {
      check(cmd, payload);
      switch (cmd) {
        case "plugin:window|destroy":
          return null;
        case "choose_export_file":
          return backend.saveAs ?? null;
        case "plugin:dialog|open":
          return backend.openFolder ?? null;
        default:
          throw new Error(`unexpected command ${cmd}`);
      }
    },
  });
  return backend;
}

const callsTo = (backend: Backend, cmd: string) => backend.calls.filter((call) => call.cmd === cmd);
const payloadsOf = (backend: Backend, cmd: string) => callsTo(backend, cmd).map((call) => call.payload);
const searchesOf = (backend: Backend) =>
  callsTo(backend, "library_search").map((call) => (call.payload as { query: SearchQuery }).query);

let user: UserEvent;

beforeEach(() => {
  user = userEvent.setup({ delay: null, pointerEventsCheck: PointerEventsCheckLevel.Never });
  localStorage.clear();
  URL.createObjectURL = vi.fn(() => "blob:thumb");
  URL.revokeObjectURL = vi.fn();
  resetThumbnails();
});

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

const send = (event: string, payload?: unknown) =>
  act(async () => {
    await emit(event, payload);
  });

const tile = (name: string) => screen.getByLabelText(name);
const findTile = (name: string) => screen.findByLabelText(name);

async function openTile(name: string) {
  await user.click(await findTile(name));
}

async function openDetails(name = "Grab-it 1.png") {
  await openTile(name);
  return screen.getByRole("complementary");
}

async function openMenu(name: string) {
  fireEvent.contextMenu(await findTile(name), { clientX: 120, clientY: 80 });
  return screen.getByRole("menu");
}

async function chooseFromMenu(name: string, action: string) {
  await user.click(within(await openMenu(name)).getByText(action));
}

const labels = (menu: HTMLElement) => within(menu).getAllByRole("menuitem").map((item) => item.textContent);

async function openTags(menu: HTMLElement) {
  await user.click(within(menu).getByText("Add tag"));
  return within(menu).getByRole("menu", { name: "Tags" });
}

async function optionsLoaded(backend: Backend) {
  await waitFor(() => expect(callsTo(backend, "library_filter_options").length).toBeGreaterThan(0));
  await settle();
}

const shownTiles = () =>
  [...document.querySelectorAll<HTMLElement>(".tile-main")].map((item) => item.getAttribute("aria-label"));

const COMPOSING = [{ isComposing: true, keyCode: 229 }, { keyCode: 229 }];

describe("LibraryWindow", () => {
  it("lists captures newest first under the day they were taken, with their tags and thumbnails", async () => {
    mockBackend([
      shot(1, { capturedAt: new Date(2026, 2, 1, 9).getTime(), tags: ["old"] }),
      shot(2, { capturedAt: new Date(2026, 2, 1, 17).getTime() }),
      shot(3, { capturedAt: new Date(2026, 2, 4, 12).getTime(), tags: ["bug", "login"] }),
    ]);
    render(<LibraryWindow />);
    const newest = await screen.findByRole("button", { name: /^Grab-it 3/ });

    const days = screen.getAllByRole("region").filter((region) => region.classList.contains("day"));
    expect(days.map((day) => [...day.querySelectorAll(".tile-main")].map((item) => item.getAttribute("aria-label")))).toEqual([
      ["Grab-it 3.png"],
      ["Grab-it 2.png", "Grab-it 1.png"],
    ]);
    expect(within(newest).getByText("bug")).toBeInTheDocument();
    expect(within(newest).getByText("login")).toBeInTheDocument();
    expect(within(days[1]).getByText("old")).toBeInTheDocument();
    expect(screen.getByText("3 captures")).toBeInTheDocument();
    await waitFor(() => expect(newest.querySelector("img")).toHaveAttribute("src", "blob:thumb"));
  });

  it("says so when there are no captures", async () => {
    mockBackend([]);
    render(<LibraryWindow />);
    expect(await screen.findByText(/No captures yet/)).toBeInTheDocument();
    expect(screen.getByText("0 captures")).toBeInTheDocument();
  });

  it("says so for a capture whose thumbnail cannot be read", async () => {
    const backend = mockBackend([shot(1), recording(2)]);
    backend.failIds = { library_thumbnail: [1, 2] };
    render(<LibraryWindow />);
    const card = await findTile("Grab-it 1.png");
    expect(await within(card).findByText("No preview")).toBeInTheDocument();
    expect(within(tile("Grab-it 2.mp4")).queryByText("No preview")).not.toBeInTheDocument();
  });

  it("edits a capture's tags as chips", async () => {
    const backend = mockBackend([shot(1, { tags: ["old"] })]);
    render(<LibraryWindow />);
    const details = await openDetails();

    await user.click(within(details).getByRole("button", { name: "Remove tag old" }));
    const input = within(details).getByLabelText("Tags");
    await user.type(input, " bug, , design {Enter}BUG{Enter}");
    await user.type(input, "ui");
    COMPOSING.forEach((composing) => fireEvent.keyDown(input, { key: "Enter", ...composing }));
    expect(input).toHaveValue("ui");
    fireEvent.blur(input);
    await waitFor(() => expect(callsTo(backend, "library_set_tags")).toHaveLength(4));
    expect(input).toHaveValue("");
    const card = tile("Grab-it 1.png");
    expect(await within(card).findByText("ui")).toBeInTheDocument();
    expect(within(card).queryByText("old")).not.toBeInTheDocument();

    await user.type(input, "ab{Backspace>4/}");
    expect(input).toHaveValue("");
    expect(within(details).getByRole("button", { name: "Remove tag ui" })).toBeInTheDocument();

    await user.type(input, "{Backspace}");
    await waitFor(() => expect(within(card).queryByText("ui")).not.toBeInTheDocument());
    expect(within(details).getByRole("button", { name: "Remove tag design" })).toBeInTheDocument();
    expect(payloadsOf(backend, "library_set_tags")).toEqual([
      { id: 1, tags: [] },
      { id: 1, tags: ["bug"] },
      { id: 1, tags: ["bug", "design"] },
      { id: 1, tags: ["bug", "design", "ui"] },
      { id: 1, tags: ["bug", "design"] },
    ]);
  });

  it("copies and pins a capture, and copies its text, from its tile", async () => {
    const backend = mockBackend([shot(1)]);
    backend.ocr[1] = "Invoice 2026-03\nTotal due: $12";
    render(<LibraryWindow />);
    await user.click(await screen.findByRole("button", { name: "Copy Grab-it 1.png" }));
    expect(await screen.findByText("Copied to the clipboard")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Copy the text in Grab-it 1.png" }));
    expect(await screen.findByText("Copied 2 lines of text")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Pin Grab-it 1.png" }));

    await waitFor(() => expect(payloadsOf(backend, "library_pin")).toEqual([{ id: 1 }]));
    expect(payloadsOf(backend, "library_copy")).toEqual([{ id: 1 }]);
    expect(payloadsOf(backend, "library_copy_text")).toEqual([{ id: 1 }]);
    expect(callsTo(backend, "library_image")).toHaveLength(0);
  });

  it("shows the text in a capture in its details, selectable, and copies it", async () => {
    const backend = mockBackend([shot(1)]);
    backend.ocr[1] = "Error 503: upstream timed out";
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");

    expect(await screen.findByLabelText("Text found in the image")).toHaveTextContent("Error 503: upstream timed out");
    await user.click(screen.getByRole("button", { name: "Copy text" }));
    expect(await screen.findByText("Copied 1 line of text")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Copy the text" }));
    await waitFor(() => expect(callsTo(backend, "library_copy_text")).toHaveLength(2));
  });

  it("reads a capture OCR has not got to yet when its text is copied", async () => {
    const backend = mockBackend([shot(1)]);
    backend.unread = { 1: "Fresh text" };
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");
    expect(await screen.findByText("Not read yet. Copy reads it now.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Copy the text" }));
    expect(await screen.findByText("Copied 1 line of text")).toBeInTheDocument();
    expect(backend.ocr[1]).toBe("Fresh text");
  });

  it("says when a capture has no text, and copying it explains why", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");
    expect(await screen.findByText("No text found in this image.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy the text" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Copy the text in Grab-it 1.png" }));
    expect(await screen.findByText("No text found in this capture.")).toBeInTheDocument();
    expect(callsTo(backend, "library_copy_text")).toHaveLength(1);
  });

  it("closes the details with Escape or their Close button", async () => {
    mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await openDetails();
    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("Capture details")).not.toBeInTheDocument();

    fireEvent.click(tile("Grab-it 1.png"));
    await user.click(screen.getByRole("button", { name: "Close details" }));
    expect(screen.queryByLabelText("Capture details")).not.toBeInTheDocument();
  });

  it("resizes the details from the keyboard and remembers the width", async () => {
    mockBackend([shot(1)]);
    const { unmount } = render(<LibraryWindow />);
    const details = await openDetails();
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial}px` });

    const handle = screen.getByRole("separator", { name: "Resize details" });
    fireEvent.keyDown(handle, { key: "ArrowLeft" });
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial + 16}px` });
    fireEvent.keyDown(handle, { key: "ArrowLeft", shiftKey: true });
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial + 80}px` });
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial + 64}px` });
    fireEvent.keyDown(handle, { key: "End" });
    expect(handle).toHaveAttribute("aria-valuenow", String(DETAILS_WIDTH.max));
    fireEvent.keyDown(handle, { key: "Home" });
    expect(handle).toHaveAttribute("aria-valuenow", String(DETAILS_WIDTH.min));

    unmount();
    render(<LibraryWindow />);
    expect(await openDetails()).toHaveStyle({ width: `${DETAILS_WIDTH.min}px` });
  });

  it("resizes the details by dragging their edge, and resets them with a double-click", async () => {
    HTMLElement.prototype.setPointerCapture = vi.fn();
    onTestFinished(() => void Reflect.deleteProperty(HTMLElement.prototype, "setPointerCapture"));
    mockBackend([shot(1)]);
    render(<LibraryWindow />);
    const details = await openDetails();
    const handle = screen.getByRole("separator", { name: "Resize details" });

    fireEvent.pointerDown(handle, { button: 0, clientX: 500 });
    fireEvent.pointerMove(handle, { clientX: 460 });
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial + 40}px` });
    fireEvent.pointerUp(handle);
    fireEvent.pointerMove(handle, { clientX: 300 });
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial + 40}px` });

    fireEvent.doubleClick(handle);
    expect(details).toHaveStyle({ width: `${DETAILS_WIDTH.initial}px` });
  });

  it("remembers the thumbnail size", async () => {
    mockBackend([]);
    const { unmount } = render(<LibraryWindow />);
    fireEvent.change(screen.getByRole("slider", { name: "Thumbnail size" }), { target: { value: "260" } });
    expect(screen.getByRole("main")).toHaveStyle({ "--row-h": "260px" });

    unmount();
    render(<LibraryWindow />);
    expect(screen.getByRole("slider", { name: "Thumbnail size" })).toHaveValue("260");
    await settle();
  });

  it("keeps arrow navigation after clicking a tile or a details arrow", async () => {
    mockBackend([shot(1), shot(2), shot(3)]);
    render(<LibraryWindow />);
    const middle = await findTile("Grab-it 2.png");
    fireEvent.click(middle);
    expect(middle).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(tile("Grab-it 1.png")).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(screen.getByRole("button", { name: "Previous capture" }));
    expect(screen.getByLabelText("Capture details")).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    expect(tile("Grab-it 3.png")).toHaveAttribute("aria-pressed", "true");
  });

  it("moves between rows with the up and down arrows, to the nearest tile, and opens it with Cmd+Enter", async () => {
    const backend = mockBackend([1, 2, 3, 4, 5].map((id) => shot(id)));
    const boxes: Record<string, [left: number, top: number, width: number, height?: number]> = {
      5: [0, 0, 100, 106],
      4: [110, 0, 100],
      3: [220, 0, 100],
      2: [0, 110, 150],
      1: [160, 110, 160],
    };
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const [left, top, width, height = 100] = boxes[this.dataset.shotId ?? ""] ?? [0, 0, 0];
      return new DOMRect(left, top, width, height);
    });
    render(<LibraryWindow />);
    await openTile("Grab-it 4.png");
    const at = (id: number) => tile(`Grab-it ${id}.png`);

    await user.keyboard("{ArrowDown}");
    expect(at(1)).toHaveFocus();
    expect(at(1)).toHaveAttribute("aria-pressed", "true");
    await user.keyboard("{ArrowDown}");
    expect(at(1)).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(at(3)).toHaveFocus();

    await user.keyboard("{Meta>}{Enter}{/Meta}");
    await waitFor(() => expect(payloadsOf(backend, "library_open")).toEqual([{ id: 3 }]));
  });

  it("reaches the details a few Tabs after the tile in use, however many captures there are", async () => {
    mockBackend(Array.from({ length: 30 }, (_, index) => shot(index + 1)));
    render(<LibraryWindow />);
    await openTile("Grab-it 20.png");
    expect(tile("Grab-it 20.png")).toHaveFocus();

    const details = screen.getByLabelText("Capture details");
    let tabs = 0;
    while (!details.contains(document.activeElement) && tabs < 20) {
      await user.tab();
      tabs += 1;
    }
    expect(tabs).toBeLessThan(10);

    await user.tab({ shift: true });
    while (!document.activeElement?.closest(".tile")) await user.tab({ shift: true });
    expect(tile("Grab-it 20.png").closest("li")).toContainElement(document.activeElement as HTMLElement);

    tile("Grab-it 20.png").focus();
    await user.keyboard("{ArrowRight}");
    expect(tile("Grab-it 19.png")).toHaveFocus();
    expect(document.querySelectorAll(".tile-main:not([tabindex='-1'])")).toHaveLength(1);
    expect(tile("Grab-it 19.png")).toHaveAttribute("tabindex", "0");
  });

  it("offers every action of a tile's menu in the details, by keyboard", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 2.png");
    const more = screen.getByRole("button", { name: "More actions" });
    more.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("menuitem", { name: /Rename/ })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(more).toHaveFocus();

    await user.click(more);
    expect(screen.getByRole("menu")).toBeInTheDocument();
    await user.click(more);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    await user.click(more);
    await user.click(screen.getByRole("menuitem", { name: /Move to Trash/ }));
    await waitFor(() => expect(payloadsOf(backend, "library_trash")).toEqual([{ id: 2 }]));
  });

  it("steps captures with the arrow keys while the details have focus", async () => {
    mockBackend([shot(1), shot(2), shot(3)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 2.png");
    const showing = (name: string) => expect(within(screen.getByLabelText("Capture details")).getAllByText(name).length).toBeGreaterThan(0);
    showing("Grab-it 2.png");

    screen.getByRole("button", { name: "Keep forever" }).focus();
    await user.keyboard("{ArrowRight}");
    showing("Grab-it 1.png");
    expect(screen.getByLabelText("Capture details")).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    showing("Grab-it 1.png");
    await user.keyboard("{ArrowUp}");
    showing("Grab-it 2.png");
    await user.keyboard("{ArrowLeft}");
    showing("Grab-it 3.png");

    await user.click(screen.getByLabelText("Notes"));
    await user.keyboard("{ArrowDown}");
    showing("Grab-it 3.png");
    fireEvent.keyDown(screen.getByLabelText("Tags"), { key: "ArrowRight" });
    showing("Grab-it 3.png");
    fireEvent.keyDown(screen.getByRole("separator", { name: "Resize details" }), { key: "ArrowRight" });
    showing("Grab-it 3.png");
    fireEvent.keyDown(screen.getByRole("button", { name: "Keep forever" }), { key: "ArrowRight", altKey: true });
    showing("Grab-it 3.png");
  });

  it("saves the note being typed when Escape closes the details", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await user.type(within(await openDetails()).getByLabelText("Notes"), "for the report{Escape}");
    expect(screen.queryByLabelText("Capture details")).not.toBeInTheDocument();
    await waitFor(() => expect(backend.shots[0].notes).toBe("for the report"));
  });

  it("saves notes when the field loses focus, keeping them there when that fails", async () => {
    const backend = mockBackend([shot(1)]);
    backend.failIds = { library_set_notes: [1] };
    render(<LibraryWindow />);
    const notes = within(await openDetails()).getByLabelText("Notes");
    await user.type(notes, "Login error on staging");
    fireEvent.blur(notes);

    expect(await screen.findByRole("alert")).toHaveTextContent("could not reach shot 1");
    expect(notes).toHaveValue("Login error on staging");

    backend.failIds = {};
    fireEvent.blur(notes);
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
    expect(payloadsOf(backend, "library_set_notes")[1]).toEqual({ id: 1, notes: "Login error on staging" });
    expect(backend.shots[0].notes).toBe("Login error on staging");
    fireEvent.blur(notes);
    expect(callsTo(backend, "library_set_notes")).toHaveLength(2);
  });

  it("saves the note being typed when its capture leaves the search results, and says it is being typed until then", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    let save = () => {};
    backend.holdNotes = new Promise((resolve) => (save = resolve));
    render(<LibraryWindow />);
    await user.type(within(await openDetails()).getByLabelText("Notes"), "ab");
    expect(payloadsOf(backend, "library_note_typing")).toEqual([{ id: 1, typing: true }]);
    expect(callsTo(backend, "library_set_notes")).toHaveLength(0);
    const [typed] = backend.shots;
    backend.shots = backend.shots.slice(1);
    await send(LIBRARY_CHANGED_EVENT);
    await waitFor(() => expect(screen.queryByRole("complementary")).not.toBeInTheDocument());
    backend.shots = [typed, ...backend.shots];
    save();
    await waitFor(() => expect(backend.shots[0].notes).toBe("ab"));
    await waitFor(() => expect(payloadsOf(backend, "library_note_typing")).toContainEqual({ id: 1, typing: false }));
  });

  it("keeps a note when stepping to the next capture and back before it has saved", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    let save = () => {};
    backend.holdNotes = new Promise((resolve) => (save = resolve));
    render(<LibraryWindow />);
    await user.type(within(await openDetails("Grab-it 2.png")).getByLabelText("Notes"), "kept");
    await user.click(screen.getByRole("button", { name: "Next capture" }));
    expect(screen.getByLabelText("Notes")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Previous capture" }));
    expect(screen.getByLabelText("Notes")).toHaveValue("kept");
    save();
    await waitFor(() => expect(backend.shots[1].notes).toBe("kept"));
    await settle();
    expect(screen.getByLabelText("Notes")).toHaveValue("kept");
  });

  it("saves the note being typed when the window closes, holding the first close when that fails", async () => {
    mockWindows("main");
    const backend = mockBackend([shot(1)]);
    const closed = () => callsTo(backend, "plugin:window|destroy").length;
    backend.failIds = { library_set_notes: [1] };
    render(<LibraryWindow />);
    await user.type(within(await openDetails()).getByLabelText("Notes"), "for the report");
    await send("tauri://close-requested");
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Could not save the note. Close again to discard it."));
    expect(closed()).toBe(0);
    backend.failIds = {};
    await send("tauri://close-requested");
    await waitFor(() => expect(closed()).toBe(1));
    expect(backend.shots[0].notes).toBe("for the report");
  });

  it("opens a capture in the editor from its details, their preview and by double-click", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await user.dblClick(await findTile("Grab-it 1.png"));
    const details = screen.getByLabelText("Capture details");
    await user.click(within(details).getByRole("button", { name: "Open in editor" }));
    fireEvent.doubleClick(details.querySelector(".details-preview")!);

    await waitFor(() => expect(payloadsOf(backend, "library_open")).toEqual([{ id: 1 }, { id: 1 }, { id: 1 }]));
  });

  it("copies, pins and shows a capture from its details", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    const details = await openDetails();
    await user.click(within(details).getByRole("button", { name: "Copy" }));
    expect(await screen.findByText("Copied to the clipboard")).toBeInTheDocument();
    await user.click(within(details).getByRole("button", { name: "Pin" }));
    await user.click(within(details).getByRole("button", { name: "Show in folder" }));

    await waitFor(() => expect(payloadsOf(backend, "library_reveal")).toEqual([{ id: 1 }]));
    expect(payloadsOf(backend, "library_copy")).toEqual([{ id: 1 }]);
    expect(payloadsOf(backend, "library_pin")).toEqual([{ id: 1 }]);
  });

  it("says why an action on a tile or in the details failed, changing nothing", async () => {
    const backend = mockBackend([
      shot(1, { aiDescription: "A Rust compiler error", aiTags: ["rust"], notes: "Kept", tags: ["bug"] }),
    ]);
    const actions: [button: string, command: string][] = [
      ["Copy Grab-it 1.png", "library_copy"],
      ["Copy the text in Grab-it 1.png", "library_copy_text"],
      ["Edit Grab-it 1.png", "library_open"],
      ["Pin Grab-it 1.png", "library_pin"],
      ["Keep Grab-it 1.png forever", "library_set_keep"],
      ["Copy text", "library_copy_text"],
      ["Open in editor", "library_open"],
      ["Show in folder", "library_reveal"],
      ["Keep forever", "library_set_keep"],
      ["Remove AI tag rust", "library_remove_ai_tag"],
      ["Analyse again", "ai_redescribe"],
      ["Clear AI description", "ai_clear"],
    ];
    backend.failIds = Object.fromEntries(actions.map(([, command]) => [command, [1]]));
    render(<LibraryWindow />);
    const details = await openDetails();

    for (const [button, command] of actions) {
      const before = callsTo(backend, command).length;
      await user.click(screen.getByLabelText(button));
      expect(await screen.findByRole("alert"), button).toHaveTextContent("could not reach shot 1");
      expect(callsTo(backend, command), button).toHaveLength(before + 1);
      await user.click(screen.getByLabelText("Dismiss error"));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    }
    expect(within(details).getByRole("button", { name: "Keep forever" })).toHaveAttribute("aria-pressed", "false");
    expect(within(details).getByText("A Rust compiler error")).toBeInTheDocument();
    expect(within(details).getByText("rust")).toBeInTheDocument();
  });

  it("opens the tile a double-click started on when the grid moves under the second click", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    render(<LibraryWindow />);
    const first = await findTile("Grab-it 1.png");
    const second = tile("Grab-it 2.png");

    fireEvent.click(first, { detail: 1 });
    fireEvent.click(second, { detail: 2 });
    fireEvent.doubleClick(second, { detail: 2 });

    await waitFor(() => expect(callsTo(backend, "library_open")).toHaveLength(1));
    expect(callsTo(backend, "library_open")[0].payload).toEqual({ id: 1 });
    expect(first).toHaveAttribute("aria-pressed", "true");
    expect(second).toHaveAttribute("aria-pressed", "false");
  });

  it("opens the tile a double-click started on when the details open under the second click", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    fireEvent.click(await findTile("Grab-it 1.png"), { detail: 1 });
    const star = within(screen.getByRole("complementary")).getByRole("button", { name: "Keep forever" });

    fireEvent.click(star, { detail: 2 });
    fireEvent.doubleClick(star, { detail: 2 });
    await waitFor(() => expect(payloadsOf(backend, "library_open")).toEqual([{ id: 1 }]));
    expect(callsTo(backend, "library_set_keep")).toHaveLength(0);

    fireEvent.click(star, { detail: 1 });
    fireEvent.click(star, { detail: 2 });
    fireEvent.doubleClick(star, { detail: 2 });
    await waitFor(() => expect(callsTo(backend, "library_set_keep")).toHaveLength(2));
    expect(callsTo(backend, "library_open")).toHaveLength(1);
  });

  it("opens the tile whose Edit button is clicked, not the one clicked before", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");

    await user.click(screen.getByRole("button", { name: "Edit Grab-it 2.png" }));

    await waitFor(() => expect(callsTo(backend, "library_open")).toHaveLength(1));
    expect(callsTo(backend, "library_open")[0].payload).toEqual({ id: 2 });
  });

  it.each([
    ["capture", shot(2), "Delete this capture and its annotations?", "Capture deleted"],
    ["recording", recording(2), "Delete this recording and its edits?", "Recording deleted"],
  ])("deletes a %s only after confirmation", async (_, item, question, notice) => {
    const backend = mockBackend([shot(1), item]);
    render(<LibraryWindow />);
    const details = await openDetails(item.fileName);
    await user.click(within(details).getByRole("button", { name: "Delete…" }));
    expect(within(details).getByText(question)).toBeInTheDocument();
    await user.click(within(details).getByRole("button", { name: "Cancel" }));
    expect(within(details).queryByText(question)).not.toBeInTheDocument();

    await user.click(within(details).getByRole("button", { name: "Delete…" }));
    expect(callsTo(backend, "library_delete")).toHaveLength(0);
    await user.click(within(details).getByRole("button", { name: "Delete permanently" }));

    expect(await screen.findByText(notice)).toBeInTheDocument();
    expect(payloadsOf(backend, "library_delete")).toEqual([{ id: 2 }]);
    expect(shownTiles()).toEqual(["Grab-it 1.png"]);
    expect(screen.getByText("1 capture")).toBeInTheDocument();
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
  });

  it("keeps a capture that could not be deleted", async () => {
    const backend = mockBackend([shot(1)]);
    backend.failIds = { library_delete: [1] };
    render(<LibraryWindow />);
    const details = await openDetails();
    await user.click(within(details).getByRole("button", { name: "Delete…" }));
    await user.click(within(details).getByRole("button", { name: "Delete permanently" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("could not reach shot 1");
    expect(shownTiles()).toEqual(["Grab-it 1.png"]);
    expect(within(details).getByRole("button", { name: "Delete…" })).toBeInTheDocument();
  });

  it("keeps the keyboard near a capture that is renamed or removed", async () => {
    const backend = mockBackend([shot(1), shot(2), shot(3), shot(4)]);
    render(<LibraryWindow />);
    (await findTile("Grab-it 3.png")).focus();
    const choose = async (name: RegExp) => {
      fireEvent.contextMenu(document.activeElement!);
      await user.click(within(screen.getByRole("menu")).getByRole("menuitem", { name }));
    };
    await choose(/Rename/);
    await user.keyboard("Login bug{Enter}");
    await waitFor(() => expect(tile("Login bug.png")).toHaveFocus());

    await choose(/Move to Trash/);
    await waitFor(() => expect(tile("Grab-it 2.png")).toHaveFocus());

    await openTile("Grab-it 1.png");
    screen.getByRole("button", { name: "Delete…" }).focus();
    await user.keyboard("{Enter}{Enter}");
    expect(screen.getByRole("button", { name: "Delete…" })).toHaveFocus();
    await user.keyboard("{Enter}{Shift>}{Tab}{/Shift}{Enter}");
    await waitFor(() => expect(tile("Grab-it 2.png")).toHaveFocus());

    backend.shots = backend.shots.filter((item) => item.id !== 2);
    await send(LIBRARY_CHANGED_EVENT);
    await waitFor(() => expect(tile("Grab-it 4.png")).toHaveFocus());
  });

  it("selects no page text with Ctrl A outside a field, only the text found in an image when that has the focus", async () => {
    mockBackend([shot(1)]).ocr[1] = "Invoice 42";
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");
    expect(fireEvent.keyDown(tile("Grab-it 1.png"), { key: "a", ctrlKey: true })).toBe(false);
    expect(String(getSelection())).toBe("");
    expect(fireEvent.keyDown(screen.getByLabelText("Notes"), { key: "a", ctrlKey: true })).toBe(true);

    const found = await screen.findByLabelText("Text found in the image");
    expect(fireEvent.keyDown(found, { key: "a", ctrlKey: true })).toBe(false);
    expect(String(getSelection())).toBe(found.textContent);
    getSelection()?.removeAllRanges();
  });

  it("tells a screen reader a tile's window, app, time and tags", async () => {
    mockBackend([shot(1, { tags: ["bug", "login"] })]);
    render(<LibraryWindow />);
    const described = (await findTile("Grab-it 1.png")).getAttribute("aria-description");
    expect(described).toMatch(/^Docs, firefox, .*\d.*, bug, login$/);
  });

  it("loads more captures a page at a time", async () => {
    const backend = mockBackend([shot(1), shot(2), shot(3)]);
    backend.pageSize = 2;
    render(<LibraryWindow />);
    const more = await screen.findByRole("button", { name: "Load more" });
    expect(shownTiles()).toEqual(["Grab-it 3.png", "Grab-it 2.png"]);

    backend.fail = "the library is locked";
    await user.click(more);
    expect(await screen.findByRole("alert")).toHaveTextContent("the library is locked");
    backend.fail = undefined;
    await user.click(more);

    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 3.png", "Grab-it 2.png", "Grab-it 1.png"]));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(payloadsOf(backend, "library_list").pop()).toEqual({ offset: 2, limit: PAGE_SIZE });
    expect(screen.queryByRole("button", { name: "Load more" })).not.toBeInTheDocument();
  });

  it("keeps everything already loaded, and the open details, when the library changes", async () => {
    const backend = mockBackend([1, 2, 3, 4, 5].map((id) => shot(id)));
    backend.pageSize = 2;
    render(<LibraryWindow />);
    await user.click(await screen.findByRole("button", { name: "Load more" }));
    await openTile("Grab-it 3.png");
    await user.type(screen.getByLabelText("Notes"), "half a thought");

    backend.shots = [...backend.shots, shot(6)];
    await send(LIBRARY_CHANGED_EVENT);
    expect(await findTile("Grab-it 6.png")).toBeInTheDocument();
    expect(shownTiles()).toHaveLength(4);
    expect(screen.getByLabelText("Notes")).toHaveValue("half a thought");
  });

  it("forgets a page still loading for an earlier search", async () => {
    const backend = mockBackend([shot(1), shot(2), shot(3), shot(4, { app: "code" })]);
    backend.pageSize = 2;
    render(<LibraryWindow />);
    const more = await screen.findByRole("button", { name: "Load more" });
    let arrive = () => {};
    backend.holdList = new Promise((resolve) => (arrive = resolve));
    await user.click(more);
    await user.type(screen.getByRole("searchbox"), "code{Enter}");
    await screen.findByText("1 result");
    await act(async () => arrive());
    expect(shownTiles()).toEqual(["Grab-it 4.png"]);
    expect(screen.getByText("1 result")).toBeInTheDocument();
  });

  it("loads thumbnails and the next page as they scroll near", async () => {
    const watched = new Map<Element, (entries: Partial<IntersectionObserverEntry>[]) => void>();
    vi.stubGlobal(
      "IntersectionObserver",
      class {
        constructor(private seen: (entries: Partial<IntersectionObserverEntry>[]) => void) {}
        observe = (element: Element) => watched.set(element, this.seen);
        unobserve = (element: Element) => watched.delete(element);
        disconnect = () => {};
      },
    );
    onTestFinished(() => void vi.unstubAllGlobals());
    const scrollNear = (element: Element) =>
      act(async () => watched.get(element)?.([{ target: element, isIntersecting: true }]));
    const backend = mockBackend([shot(1), shot(2), shot(3)]);
    backend.pageSize = 2;
    render(<LibraryWindow />);
    const more = await screen.findByRole("button", { name: "Load more" });
    expect(callsTo(backend, "library_thumbnail")).toHaveLength(0);

    await scrollNear(tile("Grab-it 2.png").querySelector(".thumb")!);
    expect(payloadsOf(backend, "library_thumbnail")).toEqual([{ id: 2 }]);
    backend.fail = "the clipboard is busy";
    await user.click(screen.getByRole("button", { name: "Copy Grab-it 2.png" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("the clipboard is busy");
    backend.fail = undefined;
    await scrollNear(more.parentElement!);
    await waitFor(() => expect(shownTiles()).toHaveLength(3));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Copy Grab-it 2.png" }));
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });

  it("offers a way back to the top once scrolled", async () => {
    mockBackend([shot(1)]);
    render(<LibraryWindow />);
    const list = await screen.findByRole("region", { name: "Captures" });
    expect(screen.queryByRole("button", { name: "Back to top" })).not.toBeInTheDocument();
    fireEvent.scroll(list, { target: { scrollTop: 400 } });

    const scrollTo = (list.scrollTo = vi.fn());
    await user.click(screen.getByRole("button", { name: "Back to top" }));
    expect(scrollTo).toHaveBeenCalledWith({ top: 0, behavior: "smooth" });
  });

  it("refreshes when the library changes", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await findTile("Grab-it 1.png");
    await settle();

    backend.shots = [...backend.shots, shot(2)];
    await send(LIBRARY_CHANGED_EVENT);

    expect(await findTile("Grab-it 2.png")).toBeInTheDocument();
  });

  it("stars a capture Keep forever from its tile or its details, and unstars it", async () => {
    const backend = mockBackend([shot(1), shot(2, { keep: true })]);
    render(<LibraryWindow />);
    const details = await openDetails();
    const onTile = screen.getByRole("button", { name: "Keep Grab-it 1.png forever" });
    const star = within(details).getByRole("button", { name: "Keep forever" });
    expect(onTile).toHaveAttribute("aria-pressed", "false");
    expect(star).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "Keep Grab-it 2.png forever" })).toHaveAttribute("aria-pressed", "true");

    await user.click(onTile);
    await waitFor(() => expect(onTile).toHaveAttribute("aria-pressed", "true"));
    expect(star).toHaveAttribute("aria-pressed", "true");
    await user.click(star);
    await waitFor(() => expect(star).toHaveAttribute("aria-pressed", "false"));
    expect(onTile).toHaveAttribute("aria-pressed", "false");
    expect(payloadsOf(backend, "library_set_keep")).toEqual([
      { id: 1, keep: true },
      { id: 1, keep: false },
    ]);
  });

  it("shows backend errors", async () => {
    const backend = mockBackend([shot(1)]);
    backend.fail = "library database error: disk I/O error";
    render(<LibraryWindow />);
    expect(await screen.findByRole("alert")).toHaveTextContent("disk I/O error");
  });

  describe("notices", () => {
    fakeTimersInEachTest();

    it("says for a moment what an automatic cleanup removed", async () => {
      mockBackend([shot(1)]);
      render(<LibraryWindow />);
      await findTile("Grab-it 1.png");
      await pass(0);

      await send(LIBRARY_CLEANED_EVENT, { count: 12, bytes: 340 * 1024 * 1024 });
      expect(screen.getByText("Cleanup removed 12 old items (340 MB)")).toBeInTheDocument();
      await pass(2000);
      expect(screen.getByText(/Cleanup removed/)).toBeInTheDocument();
      await pass(500);
      expect(screen.queryByText(/Cleanup removed/)).not.toBeInTheDocument();

      await send(LIBRARY_CLEANED_EVENT, { count: 1, bytes: 1024 * 1024, failed: 2 });
      expect(screen.getByText("Cleanup removed 1 old item (1.0 MB) but couldn't remove 2")).toBeInTheDocument();
      await send(LIBRARY_CLEANED_EVENT, { count: 0, bytes: 0, failed: 1 });
      expect(screen.getByText("Cleanup couldn't remove 1 old item")).toBeInTheDocument();
    });
  });
});

const GB = 1024 ** 3;
const MB = 1024 ** 2;

function storageBackend() {
  const backend = mockBackend([
    shot(1, { bytes: 1_000_000 }),
    shot(2, { bytes: 500_000 }),
    recording(3, { bytes: 10_800_000 }),
    recording(4, { kind: "gif", bytes: 2_000_000 }),
  ]);
  backend.disk = { free: 48 * GB, total: 256 * GB };
  return backend;
}

async function openStorage() {
  await user.click(await screen.findByRole("button", { name: /4 captures/ }));
  return screen.getByRole("dialog", { name: "Storage" });
}

const legend = (popover: HTMLElement) =>
  within(within(popover).getByRole("list", { name: "Storage by type" }))
    .getAllByRole("listitem")
    .map((row) => row.textContent);

describe("LibraryWindow storage", () => {
  it("shows the count and total size in a pill, opening a donut, a legend and the disk", async () => {
    storageBackend();
    render(<LibraryWindow />);
    const pill = await screen.findByRole("button", { name: /4 captures/ });
    expect(pill).toHaveTextContent("4 captures·14 MB");
    expect(pill).toHaveAttribute("aria-expanded", "false");
    expect(pill.querySelectorAll(".storage-ring-mini .storage-arc")).toHaveLength(3);

    const popover = await openStorage();
    const donut = within(popover).getByRole("img", { name: /^Storage by type/ });
    expect(donut).toHaveAccessibleName("Storage by type: Screenshots 1.4 MB, GIFs 1.9 MB, Videos 10 MB");
    expect(donut).toHaveTextContent("14 MB");
    expect(legend(popover)).toEqual([
      "Screenshots1.4 MB2 screenshots · 10%",
      "GIFs1.9 MB1 GIF · 14%",
      "Videos10 MB1 video · 76%",
    ]);
    expect(within(popover).getByText("This disk")).toBeInTheDocument();
    expect(within(popover).getByRole("meter", { name: "Grab-it's share of this disk" })).toHaveAttribute(
      "aria-valuetext",
      "14 MB of 256.0 GB, 48.0 GB free",
    );
  });

  it("names a type, its size and its share in a tooltip over its arc, and what is due", async () => {
    const backend = storageBackend();
    backend.due = { video: { count: 1, bytes: 10 * MB } };
    render(<LibraryWindow />);
    const popover = await openStorage();
    const arc = (kind: string) => popover.querySelector<SVGElement>(`.storage-donut .storage-arc[data-kind="${kind}"]`)!;

    await user.hover(arc("video"));
    expect(screen.getByRole("tooltip")).toHaveTextContent("Videos · 10 MB1 video · 76% of the library10 MB due for cleanup");
    await user.hover(arc("gif"));
    expect(screen.getByRole("tooltip")).toHaveTextContent(/GIFs · 1\.9 MB1 GIF · 14% of the library$/);
    await user.unhover(arc("gif"));
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("leaves out the disk and Clean up when the backend cannot say", async () => {
    const backend = storageBackend();
    backend.disk = null;
    backend.due = undefined;
    render(<LibraryWindow />);
    const popover = await openStorage();
    expect(within(popover).queryByText("This disk")).not.toBeInTheDocument();
    expect(within(popover).queryByRole("button", { name: "Clean up" })).not.toBeInTheDocument();
    expect(legend(popover)).toHaveLength(3);
  });

  it("closes the popover with Escape, keeping the details open, or with a click outside it", async () => {
    storageBackend();
    render(<LibraryWindow />);
    await openTile("Grab-it 2.png");
    await openStorage();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Storage" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /4 captures/ })).toHaveFocus();
    expect(screen.getByRole("complementary")).toBeInTheDocument();

    fireEvent.mouseDown(await openStorage());
    expect(screen.getByRole("dialog", { name: "Storage" })).toBeInTheDocument();
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("dialog", { name: "Storage" })).not.toBeInTheDocument();
  });

  it("refreshes the pill and the open popover when the library changes", async () => {
    const backend = mockBackend([shot(1, { bytes: 1_000_000 })]);
    render(<LibraryWindow />);
    const pill = await screen.findByRole("button", { name: /1 capture/ });
    expect(pill).toHaveTextContent("977 KB");
    await user.click(pill);
    await settle();

    backend.shots = [...backend.shots, shot(2, { bytes: 2_000_000 })];
    await send(LIBRARY_CHANGED_EVENT);

    await waitFor(() => expect(screen.getByRole("button", { name: /2 captures/ })).toHaveTextContent("2.9 MB"));
    const popover = screen.getByRole("dialog", { name: "Storage" });
    expect(within(popover).getByText("2 screenshots · 100%")).toBeInTheDocument();
    expect(callsTo(backend, "library_storage").length).toBeGreaterThanOrEqual(2);
  });

  it("shows just the count when sizes cannot be read", async () => {
    const backend = storageBackend();
    backend.storageFails = true;
    render(<LibraryWindow />);
    expect(await screen.findByText("4 captures")).toBeInTheDocument();
    await waitFor(() => expect(callsTo(backend, "library_storage")).toHaveLength(1));
    expect(screen.queryByRole("button", { name: /4 captures/ })).not.toBeInTheDocument();
  });
});

describe("LibraryWindow cleanup", () => {
  function dueBackend() {
    const backend = storageBackend();
    backend.due = { gif: { count: 1, bytes: 2 * MB }, video: { count: 1, bytes: 10 * MB } };
    return backend;
  }

  async function openCleanUp() {
    await user.click(within(await openStorage()).getByRole("button", { name: "Clean up" }));
    const dialog = screen.getByRole("dialog", { name: "Clean up storage" });
    await within(dialog).findByText(/older than your Keep settings\.$/);
    return dialog;
  }

  it("says in Clean up how many files stay because Grab-it may not have made them", async () => {
    dueBackend().unproven = 1;
    render(<LibraryWindow />);
    expect(await openCleanUp()).toHaveTextContent("1 more item stays, because Grab-it can't tell whether it made it.");
  });

  it("shows what Clean up frees in the popover's footer, and stripes what is due", async () => {
    dueBackend();
    render(<LibraryWindow />);
    const popover = await openStorage();

    expect(within(popover).getByText(/Cleanup frees/)).toHaveTextContent("Cleanup frees 12 MB · 2 items");
    expect(within(popover).getByRole("button", { name: "Clean up" })).toBeEnabled();
    const stripes = popover.querySelectorAll(".storage-donut .storage-arc-due");
    expect([...stripes].map((stripe) => stripe.getAttribute("data-kind"))).toEqual(["gif", "video"]);
    expect(stripes[0]).toHaveAttribute("pointer-events", "none");
    expect(legend(popover)).toEqual([
      "Screenshots1.4 MB2 screenshots · 10%",
      "GIFs1.9 MB1 GIF · 14% · 2.0 MB due",
      "Videos10 MB1 video · 76% · 10 MB due",
    ]);
  });

  it("offers no Clean up when nothing is older than the Keep settings", async () => {
    const backend = dueBackend();
    backend.due = {};
    render(<LibraryWindow />);
    const popover = await openStorage();
    expect(within(popover).getByText("Nothing is older than your Keep settings")).toBeInTheDocument();
    expect(within(popover).getByRole("button", { name: "Clean up" })).toBeDisabled();
    expect(popover.querySelector(".storage-arc-due")).toBeNull();
  });

  it("shows an automatic cleanup's progress in the footer, with Stop", async () => {
    const backend = dueBackend();
    render(<LibraryWindow />);
    const popover = await openStorage();
    await settle();

    await send(CLEANUP_PROGRESS_EVENT, { done: 1, total: 3, bytes: 2 * MB });
    expect(within(popover).getByText("Cleaning up · 1 of 3")).toBeInTheDocument();
    expect(within(popover).getByText("2.0 MB removed")).toBeInTheDocument();
    expect(within(popover).getByRole("progressbar", { name: "Cleanup progress" })).toHaveAttribute("aria-valuenow", "1");
    expect(within(popover).queryByRole("button", { name: "Clean up" })).not.toBeInTheDocument();

    await user.click(within(popover).getByRole("button", { name: "Stop" }));
    expect(callsTo(backend, "library_stop_clean_up")).toHaveLength(1);

    await send(CLEANUP_DONE_EVENT, { count: 1, bytes: 2 * MB });
    expect(within(popover).queryByRole("progressbar")).not.toBeInTheDocument();
    expect(within(popover).getByRole("button", { name: "Clean up" })).toBeInTheDocument();
  });

  it("closes the popover and asks how to remove items, Move to Trash first by default", async () => {
    const backend = dueBackend();
    backend.cleanUp = () => ({ count: 2, bytes: 12 * MB, failed: 0 });
    render(<LibraryWindow />);
    const dialog = await openCleanUp();

    expect(screen.queryByRole("dialog", { name: "Storage" })).not.toBeInTheDocument();
    expect(within(dialog).getByText("2 items (12 MB) are older than your Keep settings.")).toBeInTheDocument();
    const kinds = within(within(dialog).getByRole("list", { name: "Due for cleanup" })).getAllByRole("listitem");
    expect(kinds.map((row) => row.textContent)).toEqual(["1 GIF2.0 MB", "1 video10 MB"]);
    expect(within(dialog).getByRole("radio", { name: /Move to Trash/ })).toBeChecked();

    await user.click(within(dialog).getByRole("button", { name: "Move to Trash" }));

    const done = await screen.findByRole("dialog", { name: "Cleanup done" });
    expect(callsTo(backend, "library_clean_up").map((call) => call.payload)).toEqual([
      { removal: "trash", confirmed: { count: 2, bytes: 12 * MB }, retention: null },
    ]);
    expect(within(done).getByText("2 items moved to the Trash · 12 MB")).toBeInTheDocument();
    await user.click(within(done).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("says which items a cleanup could not remove, and does not call it done", async () => {
    const backend = dueBackend();
    backend.cleanUp = () => ({ count: 0, bytes: 0, failed: 2 });
    render(<LibraryWindow />);
    let dialog = await openCleanUp();
    await user.click(within(dialog).getByRole("button", { name: "Move to Trash" }));
    dialog = await screen.findByRole("dialog", { name: "Nothing was removed" });
    expect(within(dialog).getByRole("alert")).toHaveTextContent("2 items couldn't be moved to the Trash.");
    await user.click(within(dialog).getByRole("button", { name: "Done" }));

    backend.cleanUp = () => ({ count: 1, bytes: 2 * MB, failed: 1 });
    dialog = await openCleanUp();
    await user.click(within(dialog).getByRole("radio", { name: /Delete permanently/ }));
    await user.click(within(dialog).getByRole("button", { name: "Continue…" }));
    await user.click(await screen.findByRole("button", { name: "Delete permanently" }));
    dialog = await screen.findByRole("dialog", { name: "Cleanup incomplete" });
    expect(within(dialog).getByRole("alert")).toHaveTextContent("1 item couldn't be deleted.");
  });

  it("shows in the Storage popover that the last cleanup could not remove items", async () => {
    const backend = dueBackend();
    backend.failed = 3;
    render(<LibraryWindow />);
    const popover = await openStorage();
    expect(within(popover).getByText("The last cleanup couldn't remove 3 items")).toBeInTheDocument();
  });

  it("can switch how to remove items, or cancel without cleaning up", async () => {
    const backend = dueBackend();
    render(<LibraryWindow />);
    const dialog = await openCleanUp();
    await user.click(within(dialog).getByRole("radio", { name: /Delete permanently/ }));
    expect(within(dialog).getByRole("button", { name: "Continue…" })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("radio", { name: /Move to Trash/ }));
    expect(within(dialog).getByRole("button", { name: "Move to Trash" })).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(callsTo(backend, "library_clean_up")).toHaveLength(0);
  });

  it("pre-selects deleting permanently from Settings and asks again before it", async () => {
    const backend = dueBackend();
    backend.removal = "permanent";
    backend.cleanUp = () => ({ count: 2, bytes: 12 * MB, failed: 0 });
    render(<LibraryWindow />);
    const dialog = await openCleanUp();
    await waitFor(() => expect(within(dialog).getByRole("radio", { name: /Delete permanently/ })).toBeChecked());

    await user.click(within(dialog).getByRole("button", { name: "Continue…" }));
    const confirm = screen.getByRole("dialog", { name: "Delete 2 items permanently?" });
    expect(
      within(confirm).getByText("12 MB will be deleted from this computer. They won't go to the Trash, and this can't be undone."),
    ).toBeInTheDocument();
    expect(callsTo(backend, "library_clean_up")).toHaveLength(0);

    await user.click(within(confirm).getByRole("button", { name: "Back" }));
    const again = screen.getByRole("dialog", { name: "Clean up storage" });
    expect(within(again).getByRole("radio", { name: /Delete permanently/ })).toBeChecked();
    await user.click(within(again).getByRole("button", { name: "Continue…" }));
    await user.click(screen.getByRole("button", { name: "Delete permanently" }));

    const done = await screen.findByRole("dialog", { name: "Cleanup done" });
    expect(callsTo(backend, "library_clean_up").map((call) => call.payload)).toEqual([
      { removal: "permanent", confirmed: { count: 2, bytes: 12 * MB }, retention: null },
    ]);
    expect(within(done).getByText("2 items deleted · 12 MB freed")).toBeInTheDocument();
  });

  it("shows progress while it runs, and stops when asked", async () => {
    const backend = dueBackend();
    let finish: (cleaned: Cleaned) => void = () => {};
    backend.cleanUp = () => new Promise((resolve) => (finish = resolve));
    render(<LibraryWindow />);
    const dialog = await openCleanUp();
    await user.click(within(dialog).getByRole("button", { name: "Move to Trash" }));

    const running = screen.getByRole("dialog", { name: "Moving to the Trash…" });
    expect(within(running).getByText("0 of 2 items · 0 B of 12 MB")).toBeInTheDocument();
    await settle();
    await send(CLEANUP_PROGRESS_EVENT, { done: 1, total: 2, bytes: 2 * MB });
    expect(within(running).getByText("1 of 2 items · 2.0 MB of 12 MB")).toBeInTheDocument();
    expect(within(running).getByRole("progressbar", { name: "Cleanup progress" })).toHaveAttribute("aria-valuenow", "1");

    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Moving to the Trash…" })).toBeInTheDocument();

    await user.click(within(running).getByRole("button", { name: "Stop" }));
    expect(callsTo(backend, "library_stop_clean_up")).toHaveLength(1);
    expect(within(running).getByRole("button", { name: "Stopping…" })).toBeDisabled();

    await act(async () => {
      finish({ count: 1, bytes: 2 * MB, failed: 0 });
      await emit(CLEANUP_DONE_EVENT, { count: 1, bytes: 2 * MB });
    });
    const stopped = await screen.findByRole("dialog", { name: "Stopped" });
    expect(within(stopped).getByText("1 item moved to the Trash · 2.0 MB · 1 left")).toBeInTheDocument();
  });

  it("offers nothing to remove when what is due cannot be read", async () => {
    const backend = dueBackend();
    render(<LibraryWindow />);
    const popover = await openStorage();
    await settle();
    backend.fail = "the library is locked";
    await user.click(within(popover).getByRole("button", { name: "Clean up" }));

    const dialog = screen.getByRole("dialog", { name: "Clean up storage" });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("the library is locked");
    expect(within(dialog).getByRole("button", { name: "Move to Trash" })).toBeDisabled();
  });

  it("shows what is due when the dialog opens, not when the popover first measured", async () => {
    const backend = dueBackend();
    render(<LibraryWindow />);
    const popover = await openStorage();
    expect(within(popover).getByText(/Cleanup frees/)).toHaveTextContent("Cleanup frees 12 MB · 2 items");

    backend.due = { gif: { count: 1, bytes: 2 * MB }, video: { count: 2, bytes: 20 * MB } };
    await user.click(within(popover).getByRole("button", { name: "Clean up" }));
    const dialog = screen.getByRole("dialog", { name: "Clean up storage" });
    expect(await within(dialog).findByText("3 items (22 MB) are older than your Keep settings.")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("radio", { name: /Delete permanently/ }));
    await user.click(within(dialog).getByRole("button", { name: "Continue…" }));
    expect(screen.getByRole("dialog", { name: "Delete 3 items permanently?" })).toBeInTheDocument();
  });

  it("measures again when the popover opens", async () => {
    const backend = dueBackend();
    render(<LibraryWindow />);
    await screen.findByRole("button", { name: /4 captures/ });
    backend.due = { video: { count: 1, bytes: 10 * MB } };
    const popover = await openStorage();
    await waitFor(() => expect(within(popover).getByText(/Cleanup frees/)).toHaveTextContent("Cleanup frees 10 MB · 1 item"));
  });

  it("deletes nothing, and asks again, when more became due after confirming", async () => {
    const backend = dueBackend();
    backend.cleanUp = vi.fn(() => ({ count: 2, bytes: 12 * MB, failed: 0 }));
    render(<LibraryWindow />);
    const dialog = await openCleanUp();
    await within(dialog).findByText("2 items (12 MB) are older than your Keep settings.");
    await user.click(within(dialog).getByRole("radio", { name: /Delete permanently/ }));
    await user.click(within(dialog).getByRole("button", { name: "Continue…" }));
    const confirm = screen.getByRole("dialog", { name: "Delete 2 items permanently?" });

    backend.due = { gif: { count: 1, bytes: 2 * MB }, video: { count: 3, bytes: 30 * MB } };
    await user.click(within(confirm).getByRole("button", { name: "Delete permanently" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("More is due now than when you confirmed");
    expect(backend.cleanUp).not.toHaveBeenCalled();
    const again = screen.getByRole("dialog", { name: "Clean up storage" });
    expect(await within(again).findByText("4 items (32 MB) are older than your Keep settings.")).toBeInTheDocument();
    await user.click(within(again).getByRole("button", { name: "Continue…" }));
    await user.click(screen.getByRole("button", { name: "Delete permanently" }));
    await screen.findByRole("dialog", { name: "Cleanup done" });
    expect(callsTo(backend, "library_clean_up").map((call) => call.payload)).toEqual([
      { removal: "permanent", confirmed: { count: 2, bytes: 12 * MB }, retention: null },
      { removal: "permanent", confirmed: { count: 4, bytes: 32 * MB }, retention: null },
    ]);
  });

  it("opens Storage settings from the popover", async () => {
    dueBackend();
    const onOpenSettings = vi.fn();
    render(<LibraryWindow onOpenSettings={onOpenSettings} />);
    const popover = await openStorage();
    await user.click(within(popover).getByRole("button", { name: "Storage settings…" }));
    expect(onOpenSettings).toHaveBeenCalledWith("storage");
    expect(screen.queryByRole("dialog", { name: "Storage" })).not.toBeInTheDocument();
  });

  it("opens the Settings window from the popover on its own", async () => {
    const backend = dueBackend();
    render(<LibraryWindow />);
    const popover = await openStorage();
    await user.click(within(popover).getByRole("button", { name: "Storage settings…" }));
    expect(callsTo(backend, "open_target").map((call) => call.payload)).toEqual([{ target: "settings" }]);
  });
});

describe("LibraryWindow recordings", () => {
  it("shows a recording among the captures with its length, and plays or edits it", async () => {
    const backend = mockBackend([shot(1), recording(2)]);
    render(<LibraryWindow />);
    const card = await findTile("Grab-it 2.mp4");
    const tile = card.closest("li")!;
    expect(within(tile).getByText("0:46")).toBeInTheDocument();
    expect(within(tile).getByText(/^Video · /)).toBeInTheDocument();
    expect(within(tile).queryByRole("button", { name: "Copy Grab-it 2.mp4" })).not.toBeInTheDocument();
    expect(within(tile).queryByRole("button", { name: "Pin Grab-it 2.mp4" })).not.toBeInTheDocument();

    await user.click(within(tile).getByRole("button", { name: "Play Grab-it 2.mp4" }));
    await user.click(within(tile).getByRole("button", { name: "Edit Grab-it 2.mp4" }));
    await user.click(within(tile).getByRole("button", { name: "Show Grab-it 2.mp4 in its folder" }));
    await user.dblClick(card);

    await waitFor(() => expect(callsTo(backend, "library_open")).toHaveLength(2));
    expect(callsTo(backend, "library_play")[0].payload).toEqual({ id: 2 });
    expect(callsTo(backend, "library_reveal")[0].payload).toEqual({ id: 2 });
    expect(callsTo(backend, "library_open")[0].payload).toEqual({ id: 2 });
  });

  it("shows a recording's details without the text and AI sections", async () => {
    const backend = mockBackend([recording(2, { tags: ["demo"] })]);
    render(<LibraryWindow />);
    await openTile("Grab-it 2.mp4");

    const details = screen.getByLabelText("Recording details");
    expect(within(details).getAllByText("0:46")).toHaveLength(2);
    expect(within(details).getByText("10.3 MB")).toBeInTheDocument();
    expect(within(details).getByText("1920 × 1080")).toBeInTheDocument();
    expect(within(details).queryByLabelText("Text in image")).not.toBeInTheDocument();
    expect(within(details).queryByLabelText("AI description")).not.toBeInTheDocument();
    expect(within(details).getByText("demo")).toBeInTheDocument();

    await user.click(within(details).getByRole("button", { name: "Open in the recording editor" }));
    await user.click(within(details).getByRole("button", { name: "Play" }));
    await waitFor(() => expect(callsTo(backend, "library_play")).toHaveLength(1));
    expect(callsTo(backend, "library_open")[0].payload).toEqual({ id: 2 });
  });

  it("offers no editor for a GIF, only to play it", async () => {
    mockBackend([recording(3, { kind: "gif", durationMs: null })]);
    render(<LibraryWindow />);
    const card = await findTile("Grab-it 3.gif");
    expect(within(card.closest("li")!).getByText(/^GIF · /)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Edit Grab-it 3.gif" })).not.toBeInTheDocument();
    expect(labels(await openMenu("Grab-it 3.gif")).slice(0, 2)).toEqual(["Play", "Copy as file"]);
    await user.keyboard("{Escape}");

    await user.click(card);
    const details = screen.getByLabelText("Recording details");
    expect(within(details).queryByRole("button", { name: "Open in the recording editor" })).not.toBeInTheDocument();
    expect(within(details).getByRole("button", { name: "Play" })).toHaveClass("btn-primary");
    expect(within(details).queryByText("Length")).not.toBeInTheDocument();
  });

  it("narrows to recordings or screenshots", async () => {
    const backend = mockBackend([shot(1), recording(2)]);
    render(<LibraryWindow />);
    await findTile("Grab-it 2.mp4");

    await user.click(screen.getByRole("button", { name: "Filters" }));
    await user.click(screen.getByRole("button", { name: "Filter by type" }));
    await user.click(within(screen.getByRole("listbox", { name: "Filter by type" })).getByRole("option", { name: "Recordings" }));

    await waitFor(() => expect(screen.queryByRole("button", { name: "Grab-it 1.png" })).not.toBeInTheDocument());
    expect(tile("Grab-it 2.mp4")).toBeInTheDocument();
    const searches = callsTo(backend, "library_search").map((call) => (call.payload as { query: SearchQuery }).query);
    expect(searches[searches.length - 1].kind).toBe("recording");
  });

  it("offers filters added to what the sidebar picked, and passes Clear up to it", async () => {
    const backend = mockBackend([shot(1, { tags: ["bug"] }), shot(2, { app: "code", tags: ["bug"] }), recording(3)]);
    const up = { onKindFilter: vi.fn(), onAppFilter: vi.fn(), onTagFilter: vi.fn() };
    render(<LibraryWindow kindFilter="image" appFilter="firefox" tagFilter="bug" {...up} />);
    await findTile("Grab-it 1.png");
    expect(shownTiles()).toEqual(["Grab-it 1.png"]);
    expect(searchesOf(backend)[0]).toMatchObject({ kind: "image", app: "firefox", tag: "bug" });

    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.getByRole("button", { name: "Filter by type" })).toHaveTextContent("Screenshots");
    expect(screen.getByRole("button", { name: "Filter by app" })).toHaveTextContent("firefox");
    await user.click(screen.getByRole("button", { name: "Clear" }));
    for (const changed of Object.values(up)) expect(changed).toHaveBeenCalledWith("");
  });
});

describe("LibraryWindow right-click menu", () => {
  const ENTRIES: [entry: string, command: string, notice?: string][] = [
    ["Open in editor", "library_open"],
    ["Open in default app", "library_open_external"],
    ["Copy image", "library_copy", "Copied to the clipboard"],
    ["Copy as file", "library_copy_file", "Copied as a file"],
    ["Copy text in image", "library_copy_text", "Copied 1 line of text"],
    ["Pin to screen", "library_pin"],
    ["Show in file manager", "library_reveal"],
    ["Open containing folder", "library_open_folder"],
    ["Copy file path", "library_copy_path", "Copied the file path"],
    ["Analyse again", "ai_redescribe", "Analysing again"],
  ];

  it("offers a capture's actions and runs them from the menu", async () => {
    const backend = mockBackend([shot(1)]);
    backend.ocr[1] = "Total due: $12";
    render(<LibraryWindow />);
    await waitFor(() => expect(callsTo(backend, "library_open_with_supported")).toHaveLength(1));
    await settle();
    const menu = await openMenu("Grab-it 1.png");
    expect(menu).toHaveAccessibleName("Actions for Grab-it 1.png");
    expect(labels(menu)).toEqual([
      "Open in editor",
      "Open in default app",
      "Copy image",
      "Copy as file",
      "Copy text in image",
      "Pin to screen",
      "Rename…",
      "Duplicate",
      "Export…",
      "Show in file manager",
      "Open containing folder",
      "Copy file path",
      "Add tag",
      "Keep forever",
      "Analyse again",
      "Show details",
      "Move to Trash",
      "Delete permanently…",
    ]);
    expect(within(menu).getByText("Screenshot · 800 × 600 · firefox")).toBeInTheDocument();

    for (const [entry, command, notice] of ENTRIES) {
      await chooseFromMenu("Grab-it 1.png", entry);
      expect(screen.queryByRole("menu"), entry).not.toBeInTheDocument();
      await waitFor(() => expect(payloadsOf(backend, command), entry).toEqual([{ id: 1 }]));
      if (notice) expect(await screen.findByText(notice)).toBeInTheDocument();
    }
  });

  it("says why an action failed", async () => {
    const backend = mockBackend([shot(1)]);
    const entries = [...ENTRIES, ["Duplicate", "library_duplicate"], ["Move to Trash", "library_trash"]];
    backend.failIds = Object.fromEntries(entries.map(([, command]) => [command, [1]]));
    render(<LibraryWindow />);
    for (const [entry] of entries) {
      await chooseFromMenu("Grab-it 1.png", entry!);
      expect(await screen.findByRole("alert"), entry).toHaveTextContent("could not reach shot 1");
      await user.click(screen.getByLabelText("Dismiss error"));
    }
    expect(shownTiles()).toEqual(["Grab-it 1.png"]);
  });

  it.each([
    ["Finder", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)"],
    ["Explorer", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"],
  ])("names %s where that is the file manager", async (name, userAgent) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
    mockBackend([shot(1)]);
    render(<LibraryWindow />);
    expect(labels(await openMenu("Grab-it 1.png"))).toContain(`Show in ${name}`);
  });

  it("stars a capture and opens its details", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await chooseFromMenu("Grab-it 1.png", "Keep forever");
    await waitFor(() => expect(callsTo(backend, "library_set_keep")[0].payload).toEqual({ id: 1, keep: true }));
    const menu = await openMenu("Grab-it 1.png");
    await waitFor(() => expect(within(menu).getByRole("menuitem", { name: "Stop keeping forever" })).toBeInTheDocument());

    await user.click(within(menu).getByRole("menuitem", { name: "Show details" }));
    expect(screen.getByLabelText("Capture details")).toBeInTheDocument();
  });

  it("asks again in place before deleting permanently", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    render(<LibraryWindow />);
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Delete permanently…" }));
    expect(callsTo(backend, "library_delete")).toHaveLength(0);
    await user.hover(within(menu).getByRole("menuitem", { name: "Move to Trash" }));
    expect(within(menu).getByRole("menuitem", { name: "Delete permanently…" })).toBeInTheDocument();
    await user.click(within(menu).getByRole("menuitem", { name: "Delete permanently…" }));
    await user.click(within(menu).getByRole("menuitem", { name: "Click again to delete for good" }));

    await waitFor(() => expect(callsTo(backend, "library_delete")[0].payload).toEqual({ id: 1 }));
    expect(await screen.findByText("Capture deleted")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Grab-it 1.png" })).not.toBeInTheDocument();
  });

  it("copies and pins an edited capture with its edits, and offers its original too", async () => {
    const backend = mockBackend([shot(1, { editedAt: 5_000 })]);
    render(<LibraryWindow />);
    let menu = await openMenu("Grab-it 1.png");
    expect(labels(menu)).toContain("Copy original image");
    await user.click(within(menu).getByRole("menuitem", { name: "Copy image" }));
    await waitFor(() => expect(callsTo(backend, "editor_copy")).toHaveLength(1));
    expect(callsTo(backend, "library_annotations")[0].payload).toEqual({ id: 1 });
    expect(callsTo(backend, "library_copy")).toHaveLength(0);

    menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Copy original image" }));
    await waitFor(() => expect(callsTo(backend, "library_copy")[0].payload).toEqual({ id: 1 }));
    expect(await screen.findByText("Copied the original image")).toBeInTheDocument();
    expect(callsTo(backend, "editor_copy")).toHaveLength(1);

    await user.click(screen.getByRole("button", { name: "Pin Grab-it 1.png" }));
    await waitFor(() => expect(callsTo(backend, "editor_pin")).toHaveLength(1));
    expect(callsTo(backend, "library_pin")).toHaveLength(0);
  });

  it("is driven by the keyboard and closes with Escape, keeping the details open", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");
    const menu = await openMenu("Grab-it 1.png");
    expect(menu).toHaveFocus();
    const activeEntry = () => document.getElementById(menu.getAttribute("aria-activedescendant")!)?.textContent;

    await user.keyboard("{End}");
    expect(activeEntry()).toBe("Delete permanently…");
    await user.keyboard("{ArrowDown}");
    expect(activeEntry()).toBe("Open in editor");
    await user.keyboard("{ArrowUp}{ArrowUp}");
    expect(activeEntry()).toBe("Move to Trash");
    await user.keyboard("{Home}c");
    expect(activeEntry()).toBe("Copy image");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(payloadsOf(backend, "library_copy")).toEqual([{ id: 1 }]));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    for (const key of ["{Tab}", "{Escape}"]) {
      await openMenu("Grab-it 1.png");
      await user.keyboard(key);
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
      expect(screen.getByLabelText("Capture details")).toBeInTheDocument();
      expect(tile("Grab-it 1.png")).toHaveFocus();
    }
  });

  it("closes on a click outside it", async () => {
    mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await openMenu("Grab-it 1.png");
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("stays inside the window, its submenu too, and opens by the tile for the menu key", async () => {
    mockBackend([shot(1)]);
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("tile-main")) return new DOMRect(300, 200, 150, 100);
      if (this.classList.contains("shot-menu-sub")) return new DOMRect(0, 0, 210, 100);
      if (this.classList.contains("shot-menu")) return new DOMRect(parseFloat(this.style.left), parseFloat(this.style.top), 250, 500);
      return new DOMRect();
    });
    render(<LibraryWindow />);
    const card = await findTile("Grab-it 1.png");

    fireEvent.contextMenu(card, { clientX: window.innerWidth - 10, clientY: window.innerHeight - 10 });
    const menu = screen.getByRole("menu");
    expect(menu).toHaveStyle({ left: `${window.innerWidth - 10 - 250}px`, top: `${window.innerHeight - 8 - 500}px` });
    expect(await openTags(menu)).toHaveClass("is-left");
    fireEvent.mouseDown(document.body);

    fireEvent.contextMenu(card);
    expect(screen.getByRole("menu")).toHaveStyle({ left: "312px", top: "212px" });
    expect(await openTags(screen.getByRole("menu"))).not.toHaveClass("is-left");
  });

  it("keeps the action chosen by key in view, whatever lies under a pointer that stays", async () => {
    mockBackend([shot(1)]);
    const scrollIntoView = vi.fn(function (this: HTMLElement) {
      this.parentElement!.scrollTop = 40;
    });
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    onTestFinished(() => void Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView"));
    render(<LibraryWindow />);
    const menu = await openMenu("Grab-it 1.png");
    const last = within(menu).getByText("Delete permanently…").closest<HTMLElement>("[role=menuitem]")!;
    const pin = within(menu).getByText("Pin to screen").closest<HTMLElement>("[role=menuitem]")!;

    await user.keyboard("{End}");
    expect(scrollIntoView.mock.contexts).toEqual([last]);
    fireEvent.mouseEnter(pin, { clientX: 120, clientY: 80 });
    expect(menu).toHaveAttribute("aria-activedescendant", last.id);
    fireEvent.mouseEnter(pin, { clientX: 121, clientY: 80 });
    expect(menu).toHaveAttribute("aria-activedescendant", pin.id);
  });

  it("offers a recording's actions, and no image ones", async () => {
    const backend = mockBackend([recording(2)]);
    render(<LibraryWindow />);
    const menu = await openMenu("Grab-it 2.mp4");
    expect(labels(menu)).toEqual([
      "Play",
      "Edit in recording editor",
      "Copy as file",
      "Rename…",
      "Duplicate",
      "Export…",
      "Show in file manager",
      "Open containing folder",
      "Copy file path",
      "Add tag",
      "Keep forever",
      "Show details",
      "Move to Trash",
      "Delete permanently…",
    ]);
    expect(within(menu).getByText("Video · 0:46 · 10.3 MB")).toBeInTheDocument();
    await user.click(within(menu).getByRole("menuitem", { name: "Play" }));
    await chooseFromMenu("Grab-it 2.mp4", "Edit in recording editor");
    await waitFor(() => expect(payloadsOf(backend, "library_open")).toEqual([{ id: 2 }]));
    expect(payloadsOf(backend, "library_play")).toEqual([{ id: 2 }]);
  });

  it.each([
    ["capture", shot(1), "Capture moved to the Trash"],
    ["recording", recording(1), "Recording moved to the Trash"],
  ])("moves a %s to the Trash without asking again", async (_, item, notice) => {
    const backend = mockBackend([item, shot(2)]);
    render(<LibraryWindow />);
    await chooseFromMenu(item.fileName, "Move to Trash");

    expect(await screen.findByText(notice)).toBeInTheDocument();
    expect(payloadsOf(backend, "library_trash")).toEqual([{ id: 1 }]);
    expect(callsTo(backend, "library_delete")).toHaveLength(0);
    expect(shownTiles()).toEqual(["Grab-it 2.png"]);
  });

  it("duplicates a capture and shows the copy", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await chooseFromMenu("Grab-it 1.png", "Duplicate");

    await waitFor(() => expect(callsTo(backend, "library_duplicate")[0].payload).toEqual({ id: 1 }));
    expect(await screen.findByText("Duplicated as Grab-it 1 copy.png")).toBeInTheDocument();
    expect(await findTile("Grab-it 1 copy.png")).toBeInTheDocument();
    expect(tile("Grab-it 1.png")).toBeInTheDocument();
  });

  it("renames a capture in the menu, keeping its extension", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Rename…" }));

    const field = within(menu).getByRole("textbox", { name: "New name" });
    expect(field).toHaveFocus();
    expect(field).toHaveValue("Grab-it 1");
    expect(within(menu).getByText(".png")).toBeInTheDocument();
    await user.clear(field);
    await user.type(field, "Login bug/x{Backspace}{Backspace}");
    for (const composing of COMPOSING) {
      fireEvent.keyDown(field, { key: "Enter", ...composing });
      fireEvent.keyDown(field, { key: "Escape", ...composing });
    }
    expect(field).toHaveValue("Login bug");
    expect(field).toBeInTheDocument();
    expect(callsTo(backend, "library_rename")).toEqual([]);
    await user.keyboard("{Enter}");

    await waitFor(() =>
      expect(callsTo(backend, "library_rename")[0].payload).toEqual({ id: 1, name: "Login bug" }),
    );
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(await screen.findByText("Renamed to Login bug.png")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Login bug.png" })).toBeInTheDocument();
  });

  it("renames nothing when the name is unchanged or Escape cancels it, back to the menu", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Rename…" }));
    await user.type(within(menu).getByRole("textbox", { name: "New name" }), "Other");
    await user.keyboard("{Escape}");

    expect(within(menu).queryByRole("textbox", { name: "New name" })).not.toBeInTheDocument();
    expect(screen.getByLabelText("Capture details")).toBeInTheDocument();
    await user.click(within(menu).getByRole("menuitem", { name: "Rename…" }));
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(callsTo(backend, "library_rename")).toHaveLength(0);
  });

  it("keeps the name field open with the reason when a rename is refused", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    render(<LibraryWindow />);
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Rename…" }));
    const field = within(menu).getByRole("textbox", { name: "New name" });
    await user.clear(field);
    await user.type(field, "Grab-it 2{Enter}");

    expect(await within(menu).findByRole("alert")).toHaveTextContent("There is already a file called Grab-it 2.png.");
    expect(field).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("menu")).toBeInTheDocument();
    expect(tile("Grab-it 1.png")).toBeInTheDocument();

    await user.clear(field);
    await user.keyboard("{Enter}");
    expect(within(menu).getByRole("alert")).toHaveTextContent("Give it a name.");
    expect(callsTo(backend, "library_rename")).toHaveLength(1);
  });

  it("offers Open with… only where the system has an app chooser", async () => {
    const backend = mockBackend([shot(1), recording(2)]);
    backend.openWith = true;
    render(<LibraryWindow />);
    await waitFor(() => expect(callsTo(backend, "library_open_with_supported")).toHaveLength(1));
    const menu = await openMenu("Grab-it 1.png");
    await waitFor(() => expect(labels(menu).slice(0, 3)).toEqual(["Open in editor", "Open in default app", "Open with…"]));
    await user.click(within(menu).getByRole("menuitem", { name: "Open with…" }));
    await waitFor(() => expect(callsTo(backend, "library_open_with")[0].payload).toEqual({ id: 1 }));

    const recordingMenu = await openMenu("Grab-it 2.mp4");
    expect(labels(recordingMenu).slice(0, 3)).toEqual(["Play", "Edit in recording editor", "Open with…"]);
  });

  it("checks a capture's tags in the Add tag submenu, the most used others below", async () => {
    const backend = mockBackend([
      shot(1, { tags: ["bug"] }),
      shot(2, { tags: ["login", "ui"] }),
      shot(3, { tags: ["login"] }),
    ]);
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    const details = await openDetails();
    const menu = await openMenu("Grab-it 1.png");
    const submenu = await openTags(menu);

    expect(within(menu).getByRole("menuitem", { name: "Add tag" })).toHaveAttribute("aria-expanded", "true");
    const rows = within(submenu).getAllByRole("menuitemcheckbox");
    expect(rows.map((row) => row.textContent)).toEqual(["bug", "login", "ui"]);
    expect(rows.map((row) => row.getAttribute("aria-checked"))).toEqual(["true", "false", "false"]);
    expect(within(submenu).getByRole("menuitem", { name: "New tag…" })).toBeInTheDocument();

    const [bug, login] = rows;
    await user.click(login);
    await waitFor(() => expect(payloadsOf(backend, "library_set_tags")).toEqual([{ id: 1, tags: ["bug", "login"] }]));
    expect(login).toHaveAttribute("aria-checked", "true");

    await user.click(bug);
    await waitFor(() => expect(payloadsOf(backend, "library_set_tags")[1]).toEqual({ id: 1, tags: ["login"] }));
    expect(bug).toHaveAttribute("aria-checked", "false");

    expect(menu).toBeInTheDocument();
    const card = tile("Grab-it 1.png");
    await waitFor(() => expect(within(card).getByText("login")).toBeInTheDocument());
    expect(within(card).queryByText("bug")).not.toBeInTheDocument();
    expect(within(details).getByRole("button", { name: "Remove tag login" })).toBeInTheDocument();
    expect(within(details).queryByRole("button", { name: "Remove tag bug" })).not.toBeInTheDocument();
  });

  it("adds a new tag from the Add tag submenu", async () => {
    const backend = mockBackend([shot(1, { tags: ["bug"] }), shot(2, { tags: ["ui"] })]);
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Add tag" }));
    const submenu = within(menu).getByRole("menu", { name: "Tags" });
    await user.click(within(submenu).getByRole("menuitem", { name: "New tag…" }));

    const field = within(submenu).getByRole("textbox", { name: "New tag" });
    expect(field).toHaveFocus();
    await user.type(field, "Release, ui");
    COMPOSING.forEach((composing) => fireEvent.keyDown(field, { key: "Enter", ...composing }));
    expect(field).toBeInTheDocument();
    await user.keyboard("{Enter}");

    await waitFor(() =>
      expect(callsTo(backend, "library_set_tags")[0].payload).toEqual({ id: 1, tags: ["bug", "Release", "ui"] }),
    );
    const rows = within(submenu).getAllByRole("menuitemcheckbox");
    expect(rows.map((row) => row.textContent)).toEqual(["bug", "ui", "Release"]);
    expect(rows.every((row) => row.getAttribute("aria-checked") === "true")).toBe(true);
    expect(within(submenu).queryByRole("textbox", { name: "New tag" })).not.toBeInTheDocument();

    await user.click(within(submenu).getByRole("menuitem", { name: "New tag…" }));
    await user.type(within(submenu).getByRole("textbox", { name: "New tag" }), "draft");
    await user.keyboard("{Escape}");
    expect(within(submenu).queryByRole("textbox", { name: "New tag" })).not.toBeInTheDocument();
    expect(callsTo(backend, "library_set_tags")).toHaveLength(1);
  });

  it("drives the Add tag submenu from the keyboard, Escape going back to the menu", async () => {
    const backend = mockBackend([shot(1, { tags: ["bug"] }), shot(2, { tags: ["login"] })]);
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    const menu = await openMenu("Grab-it 1.png");
    const activeEntry = () => document.getElementById(menu.getAttribute("aria-activedescendant")!)?.textContent;

    await user.keyboard("a{ArrowRight}");
    expect(activeEntry()).toBe("bug");
    await user.keyboard("{ArrowUp}");
    expect(activeEntry()).toBe("New tag…");
    await user.keyboard("{Home}{End}");
    expect(activeEntry()).toBe("New tag…");
    await user.keyboard("l");
    expect(activeEntry()).toBe("login");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(payloadsOf(backend, "library_set_tags")).toEqual([{ id: 1, tags: ["bug", "login"] }]));
    expect(within(menu).getByRole("menuitemcheckbox", { name: "login" })).toHaveAttribute("aria-checked", "true");

    for (const key of ["{ArrowLeft}", "{Escape}"]) {
      await user.keyboard(key);
      expect(within(menu).queryByRole("menu", { name: "Tags" })).not.toBeInTheDocument();
      expect(menu).toBeInTheDocument();
      await user.keyboard("{ArrowRight}");
      expect(within(menu).getByRole("menu", { name: "Tags" })).toBeInTheDocument();
    }
    await user.keyboard("{Escape}{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("says why tags could not be saved and shows what was", async () => {
    const backend = mockBackend([shot(1, { tags: ["bug"] }), shot(2, { tags: ["login"] })]);
    backend.failIds = { library_set_tags: [1] };
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    const submenu = await openTags(await openMenu("Grab-it 1.png"));
    const login = within(submenu).getByRole("menuitemcheckbox", { name: "login" });
    await user.click(login);

    expect(await within(submenu).findByRole("alert")).toHaveTextContent("could not reach shot 1");
    expect(login).toHaveAttribute("aria-checked", "false");
  });

  it("exports a capture through the save dialog, offering PNG, JPG and WebP", async () => {
    const backend = mockBackend([shot(1)]);
    backend.saveAs = "/home/me/Desktop/Login bug.webp";
    render(<LibraryWindow />);
    await chooseFromMenu("Grab-it 1.png", "Export…");

    expect(await screen.findByText("Exported to Login bug.webp")).toBeInTheDocument();
    expect(callsTo(backend, "choose_export_file")[0].payload).toMatchObject({
      options: {
        defaultPath: "/home/me/Pictures/Grab-it/Grab-it 1.png",
        filters: [
          { name: "PNG image", extensions: ["png"] },
          { name: "JPEG image", extensions: ["jpg", "jpeg"] },
          { name: "WebP image", extensions: ["webp"] },
        ],
      },
    });
    expect(backend.lastExportFolder).toBe("/home/me/Desktop");
    expect(callsTo(backend, "library_export")[0].payload).toEqual({ id: 1, target: "/home/me/Desktop/Login bug.webp" });
  });

  it("exports a recording as a copy of its own kind", async () => {
    const backend = mockBackend([recording(2), recording(3, { kind: "gif" })]);
    backend.saveAs = "/home/me/Desktop/Demo.mp4";
    render(<LibraryWindow />);
    await chooseFromMenu("Grab-it 2.mp4", "Export…");
    await waitFor(() =>
      expect(callsTo(backend, "library_export")[0].payload).toEqual({ id: 2, target: "/home/me/Desktop/Demo.mp4" }),
    );
    expect(callsTo(backend, "choose_export_file")[0].payload).toMatchObject({
      options: { defaultPath: "/home/me/Pictures/Grab-it/Grab-it 2.mp4", filters: [{ name: "MP4 video", extensions: ["mp4"] }] },
    });

    await chooseFromMenu("Grab-it 3.gif", "Export…");
    await waitFor(() => expect(callsTo(backend, "choose_export_file")).toHaveLength(2));
    expect(callsTo(backend, "choose_export_file")[1].payload).toMatchObject({
      options: { defaultPath: "/home/me/Desktop/Grab-it 3.gif", filters: [{ name: "GIF animation", extensions: ["gif"] }] },
    });
  });

  it("exports nothing when the save dialog is cancelled", async () => {
    const backend = mockBackend([shot(1)]);
    render(<LibraryWindow />);
    await chooseFromMenu("Grab-it 1.png", "Export…");
    await waitFor(() => expect(callsTo(backend, "choose_export_file")).toHaveLength(1));
    expect(callsTo(backend, "library_export")).toHaveLength(0);
    expect(screen.queryByText(/Exported to/)).not.toBeInTheDocument();
  });
});

describe("LibraryWindow multi-select", () => {
  const selectedTiles = () =>
    [...document.querySelectorAll<HTMLElement>(".tile-main[aria-pressed='true']")].map((item) => item.getAttribute("aria-label"));

  async function selectRange(first: string, last: string) {
    fireEvent.click(await screen.findByRole("button", { name: first }));
    fireEvent.click(tile(last), { shiftKey: true });
  }

  it("toggles with Ctrl or Cmd, selects a range with Shift, and clears with Escape", async () => {
    mockBackend([shot(1), shot(2), shot(3), shot(4), shot(5)]);
    render(<LibraryWindow />);
    fireEvent.click(await findTile("Grab-it 4.png"));
    expect(selectedTiles()).toEqual(["Grab-it 4.png"]);
    expect(screen.getByLabelText("Capture details")).toBeInTheDocument();

    fireEvent.click(tile("Grab-it 2.png"), { ctrlKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 4.png", "Grab-it 2.png"]);
    expect(screen.queryByLabelText("Capture details")).not.toBeInTheDocument();

    fireEvent.click(tile("Grab-it 2.png"), { metaKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 4.png"]);
    expect(screen.getByLabelText("Capture details")).toBeInTheDocument();

    fireEvent.click(tile("Grab-it 4.png"));
    fireEvent.click(tile("Grab-it 1.png"), { shiftKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 4.png", "Grab-it 3.png", "Grab-it 2.png", "Grab-it 1.png"]);
    fireEvent.click(tile("Grab-it 5.png"), { shiftKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 5.png", "Grab-it 4.png"]);
    fireEvent.click(tile("Grab-it 2.png"), { metaKey: true });
    fireEvent.click(tile("Grab-it 1.png"), { shiftKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 2.png", "Grab-it 1.png"]);
    fireEvent.click(tile("Grab-it 4.png"), { shiftKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 4.png", "Grab-it 3.png", "Grab-it 2.png"]);
    expect(screen.queryByLabelText("Capture details")).not.toBeInTheDocument();

    fireEvent.click(tile("Grab-it 5.png"));
    fireEvent.click(tile("Grab-it 4.png"), { shiftKey: true });
    fireEvent.click(tile("Grab-it 1.png"), { ctrlKey: true });
    fireEvent.click(tile("Grab-it 2.png"), { ctrlKey: true, shiftKey: true });
    expect(selectedTiles()).toEqual(["Grab-it 5.png", "Grab-it 4.png", "Grab-it 2.png", "Grab-it 1.png"]);

    await user.keyboard("{Escape}");
    expect(selectedTiles()).toEqual([]);

    await selectRange("Grab-it 5.png", "Grab-it 3.png");
    fireEvent.click(tile("Grab-it 1.png"));
    expect(selectedTiles()).toEqual(["Grab-it 1.png"]);
    expect(screen.getByLabelText("Capture details")).toBeInTheDocument();
  });

  it("offers the bulk menu inside a multi-selection, and the usual one outside it", async () => {
    mockBackend([shot(1), recording(2), shot(3), shot(4)]);
    render(<LibraryWindow />);
    await selectRange("Grab-it 3.png", "Grab-it 1.png");
    const menu = await openMenu("Grab-it 2.mp4");
    expect(menu).toHaveAccessibleName("Actions for 3 items");
    expect(labels(menu)).toEqual(["Add tag", "Keep forever", "Export to folder…", "Move to Trash", "Delete permanently…"]);
    expect(within(menu).getByText("3 items selected")).toBeInTheDocument();
    expect(within(menu).getByText("2 screenshots · 1 recording")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(selectedTiles()).toEqual(["Grab-it 3.png", "Grab-it 2.mp4", "Grab-it 1.png"]);

    const single = await openMenu("Grab-it 4.png");
    expect(single).toHaveAccessibleName("Actions for Grab-it 4.png");
    expect(labels(single)).toContain("Rename…");
  });

  it("moves every selected item to the Trash", async () => {
    const backend = mockBackend([shot(1), shot(2), shot(3), shot(4)]);
    render(<LibraryWindow />);
    await selectRange("Grab-it 3.png", "Grab-it 1.png");
    await chooseFromMenu("Grab-it 2.png", "Move to Trash");

    expect(await screen.findByText("3 items moved to the Trash")).toBeInTheDocument();
    expect(callsTo(backend, "library_trash").map((call) => call.payload)).toEqual([{ id: 3 }, { id: 2 }, { id: 1 }]);
    expect(screen.queryByRole("button", { name: "Grab-it 1.png" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Grab-it 3.png" })).not.toBeInTheDocument();
    expect(tile("Grab-it 4.png")).toBeInTheDocument();
    expect(selectedTiles()).toEqual([]);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("asks again before deleting every selected item permanently", async () => {
    const backend = mockBackend([shot(1), shot(2), shot(3)]);
    render(<LibraryWindow />);
    await selectRange("Grab-it 3.png", "Grab-it 2.png");
    const menu = await openMenu("Grab-it 3.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Delete permanently…" }));
    expect(callsTo(backend, "library_delete")).toHaveLength(0);
    await user.click(within(menu).getByRole("menuitem", { name: "Click again to delete 2 for good" }));

    expect(await screen.findByText("2 items deleted")).toBeInTheDocument();
    expect(callsTo(backend, "library_delete").map((call) => call.payload)).toEqual([{ id: 3 }, { id: 2 }]);
    expect(tile("Grab-it 1.png")).toBeInTheDocument();
  });

  it("keeps every selected item forever, then stops keeping them all", async () => {
    const backend = mockBackend([shot(1, { keep: true }), shot(2), shot(3)]);
    render(<LibraryWindow />);
    await selectRange("Grab-it 3.png", "Grab-it 1.png");
    await chooseFromMenu("Grab-it 2.png", "Keep forever");

    await waitFor(() =>
      expect(callsTo(backend, "library_set_keep").map((call) => call.payload)).toEqual([
        { id: 3, keep: true },
        { id: 2, keep: true },
      ]),
    );
    await waitFor(() => expect(screen.getByRole("button", { name: "Keep Grab-it 3.png forever" })).toHaveAttribute("aria-pressed", "true"));

    await chooseFromMenu("Grab-it 2.png", "Stop keeping forever");
    await waitFor(() => expect(callsTo(backend, "library_set_keep")).toHaveLength(5));
    expect(callsTo(backend, "library_set_keep").slice(2).map((call) => call.payload)).toEqual([
      { id: 3, keep: false },
      { id: 2, keep: false },
      { id: 1, keep: false },
    ]);
  });

  it("exports every selected item to one folder", async () => {
    const backend = mockBackend([shot(1), recording(2), shot(3)]);
    backend.openFolder = "/home/me/Desktop/Shots";
    render(<LibraryWindow />);
    await selectRange("Grab-it 3.png", "Grab-it 1.png");
    await chooseFromMenu("Grab-it 1.png", "Export to folder…");

    expect(await screen.findByText("Exported 3 items to Shots")).toBeInTheDocument();
    expect(callsTo(backend, "plugin:dialog|open")).toHaveLength(1);
    expect(callsTo(backend, "plugin:dialog|open")[0].payload).toMatchObject({ options: { directory: true } });
    expect(callsTo(backend, "library_export").map((call) => call.payload)).toEqual([
      { id: 3, target: "/home/me/Desktop/Shots" },
      { id: 2, target: "/home/me/Desktop/Shots" },
      { id: 1, target: "/home/me/Desktop/Shots" },
    ]);
    expect(callsTo(backend, "choose_export_file")).toHaveLength(0);
  });

  it("exports nothing when the folder picker is cancelled", async () => {
    const backend = mockBackend([shot(1), shot(2)]);
    render(<LibraryWindow />);
    await selectRange("Grab-it 2.png", "Grab-it 1.png");
    await chooseFromMenu("Grab-it 1.png", "Export to folder…");

    await waitFor(() => expect(callsTo(backend, "plugin:dialog|open")).toHaveLength(1));
    expect(callsTo(backend, "library_export")).toHaveLength(0);
    expect(screen.queryByText(/Exported/)).not.toBeInTheDocument();
  });

  it.each([
    {
      entries: ["Move to Trash"],
      command: "library_trash",
      failing: [2],
      error: "Could not move 1 of 3 items to the Trash: could not reach shot 2",
      notice: "2 items moved to the Trash",
      left: ["Grab-it 2.png"],
    },
    {
      entries: ["Delete permanently…", "Click again to delete 3 for good"],
      command: "library_delete",
      failing: [3, 1],
      error: "Could not delete 2 of 3 items: could not reach shot 3",
      notice: "1 item deleted",
      left: ["Grab-it 3.png", "Grab-it 1.png"],
    },
    {
      entries: ["Keep forever"],
      command: "library_set_keep",
      failing: [3],
      error: "Could not keep 1 of 3 items forever: could not reach shot 3",
      left: ["Grab-it 3.png", "Grab-it 2.png", "Grab-it 1.png"],
    },
    {
      entries: ["Export to folder…"],
      command: "library_export",
      failing: [3],
      error: "Could not export 1 of 3 items: could not reach shot 3",
      notice: "Exported 2 items to Shots",
      left: ["Grab-it 3.png", "Grab-it 2.png", "Grab-it 1.png"],
    },
  ])("carries on past the items $command fails for, and says how many", async ({ entries, command, failing, error, notice, left }) => {
    const backend = mockBackend([shot(1), shot(2), shot(3)]);
    backend.openFolder = "/home/me/Desktop/Shots";
    backend.failIds = { [command]: failing };
    render(<LibraryWindow />);
    await selectRange("Grab-it 3.png", "Grab-it 1.png");
    const menu = await openMenu("Grab-it 2.png");
    for (const entry of entries) await user.click(within(menu).getByRole("menuitem", { name: entry }));

    expect(await screen.findByRole("alert")).toHaveTextContent(error);
    expect(payloadsOf(backend, command)).toMatchObject([{ id: 3 }, { id: 2 }, { id: 1 }]);
    if (notice) expect(screen.getByText(notice)).toBeInTheDocument();
    expect(shownTiles()).toEqual(left);
    expect(selectedTiles()).toEqual(left);
  });

  const tagsOf = (backend: Backend, id: number) => backend.shots.find((item) => item.id === id)?.tags;

  it("adds a tag to every selected item, and takes it off them all", async () => {
    const backend = mockBackend([shot(1, { tags: ["bug"] }), shot(2, { tags: ["bug", "ui"] }), shot(3), shot(4, { tags: ["docs"] })]);
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    await selectRange("Grab-it 3.png", "Grab-it 1.png");
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Add tag" }));
    const submenu = within(menu).getByRole("menu", { name: "Tags" });

    const rows = within(submenu).getAllByRole("menuitemcheckbox");
    expect(rows.map((row) => row.textContent)).toEqual(["bug", "ui", "docs"]);
    expect(rows.map((row) => row.getAttribute("aria-checked"))).toEqual(["mixed", "mixed", "false"]);

    await user.click(within(submenu).getByRole("menuitemcheckbox", { name: "bug" }));
    await waitFor(() => expect(within(submenu).getByRole("menuitemcheckbox", { name: "bug" })).toHaveAttribute("aria-checked", "true"));
    await waitFor(() => expect(callsTo(backend, "library_set_tags").map((call) => call.payload)).toEqual([{ id: 3, tags: ["bug"] }]));

    await user.click(within(submenu).getByRole("menuitemcheckbox", { name: "bug" }));
    await waitFor(() => expect(callsTo(backend, "library_set_tags")).toHaveLength(4));
    expect(tagsOf(backend, 1)).toEqual([]);
    expect(tagsOf(backend, 2)).toEqual(["ui"]);
    expect(tagsOf(backend, 3)).toEqual([]);
    expect(within(submenu).getByRole("menuitemcheckbox", { name: "bug" })).toHaveAttribute("aria-checked", "false");

    await user.click(within(submenu).getByRole("menuitem", { name: "New tag…" }));
    await user.type(within(submenu).getByRole("textbox", { name: "New tag" }), "Release{Enter}");
    await waitFor(() => expect(tagsOf(backend, 1)).toEqual(["Release"]));
    expect(tagsOf(backend, 3)).toEqual(["Release"]);
    expect(tagsOf(backend, 2)).toEqual(["ui", "Release"]);
    expect(tagsOf(backend, 4)).toEqual(["docs"]);
    expect(within(submenu).getByRole("menuitemcheckbox", { name: "Release" })).toHaveAttribute("aria-checked", "true");
  });

  it("says in the submenu how many items could not be tagged", async () => {
    const backend = mockBackend([shot(1), shot(2), shot(3, { tags: ["bug"] })]);
    backend.failIds = { library_set_tags: [2] };
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    await selectRange("Grab-it 2.png", "Grab-it 1.png");
    const menu = await openMenu("Grab-it 1.png");
    await user.click(within(menu).getByRole("menuitem", { name: "Add tag" }));
    const submenu = within(menu).getByRole("menu", { name: "Tags" });
    await user.click(within(submenu).getByRole("menuitemcheckbox", { name: "bug" }));

    expect(await within(submenu).findByRole("alert")).toHaveTextContent("Could not tag 1 of 2 items: could not reach shot 2");
    expect(tagsOf(backend, 1)).toEqual(["bug"]);
    expect(within(submenu).getByRole("menuitemcheckbox", { name: "bug" })).toHaveAttribute("aria-checked", "mixed");
  });
});

describe("LibraryWindow search", () => {
  const searchBox = () => screen.getByRole("searchbox", { name: "Search captures" });

  describe("while typing", () => {
    fakeTimersInEachTest();

    it("finds captures by what only OCR or the AI saw, once typing pauses, and highlights where", async () => {
      const backend = mockBackend([
        shot(1),
        shot(2, { app: "code", windowTitle: "main.rs" }),
        shot(3, { aiDescription: "A pineapple on a desk" }),
      ]);
      backend.ocr[1] = "Order pineapple today";
      render(<LibraryWindow />);
      await findTile("Grab-it 2.png");

      await user.type(searchBox(), "pinea");
      await pass(SEARCH_DEBOUNCE_MS - 1);
      expect(callsTo(backend, "library_search")).toHaveLength(0);

      await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 3.png", "Grab-it 1.png"]));
      const read = tile("Grab-it 1.png");
      expect(within(read).getByText("Text in image:", { exact: false })).toBeInTheDocument();
      expect(read.querySelector("mark")).toHaveTextContent("pineapple");
      const described = tile("Grab-it 3.png");
      expect(within(described).getByText("Description:", { exact: false })).toBeInTheDocument();
      expect(described.querySelector("mark")).toHaveTextContent("pineapple");
      expect(screen.getByText("2 results")).toBeInTheDocument();
      expect(searchesOf(backend).map((query) => query.text)).toEqual(["pinea"]);
    });
  });

  it("says when nothing matches and clears back to every capture", async () => {
    mockBackend([shot(1, { bytes: MB }), shot(2)]);
    render(<LibraryWindow />);
    await screen.findByRole("button", { name: /^2 captures/ });

    const spoken = document.querySelector("[aria-live='polite']")!;
    expect(spoken).toBeEmptyDOMElement();
    await user.type(searchBox(), "zebra{Enter}");
    expect(await screen.findByText(/No captures match/)).toBeInTheDocument();
    expect(spoken).toHaveTextContent("0 results");
    expect(spoken).toHaveAttribute("aria-busy", "false");
    expect(screen.queryByRole("button", { name: /captures/ })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Clear" }));
    expect(await findTile("Grab-it 2.png")).toBeInTheDocument();
    expect(searchBox()).toHaveValue("");
    expect(await screen.findByRole("button", { name: /^2 captures/ })).toBeInTheDocument();
  });

  it("jumps to the search box with /, and Escape or its button empties it", async () => {
    mockBackend([shot(1)]);
    render(<LibraryWindow />);
    const details = await openDetails();
    await user.keyboard("/");
    expect(searchBox()).toHaveFocus();
    await user.keyboard("a/b");
    expect(searchBox()).toHaveValue("a/b");

    await user.keyboard("{Escape}");
    expect(searchBox()).toHaveValue("");
    expect(details).toBeInTheDocument();
    await user.keyboard("c");
    await user.click(screen.getByRole("button", { name: "Clear search text" }));
    expect(searchBox()).toHaveValue("");
    await user.type(searchBox(), "{Escape}");
    expect(details).not.toBeInTheDocument();
  });

  it("loads more results a page at a time, saying where each matched", async () => {
    const backend = mockBackend([1, 2, 3].map((id) => shot(id, { notes: "invoice" })));
    backend.pageSize = 2;
    render(<LibraryWindow />);
    await screen.findByRole("button", { name: "Load more" });
    await user.type(searchBox(), "invoice{Enter}");
    await screen.findByText("3 results");

    await user.click(screen.getByRole("button", { name: "Load more" }));
    const last = await findTile("Grab-it 1.png");
    expect(last.querySelector("mark")).toHaveTextContent("invoice");
    expect(payloadsOf(backend, "library_search").pop()).toMatchObject({ query: { text: "invoice" }, offset: 2, limit: PAGE_SIZE });
  });

  it("filters by the date pills", async () => {
    const now = Date.now();
    mockBackend([shot(1, { capturedAt: now }), shot(2, { capturedAt: now - 40 * 86_400_000 })]);
    render(<LibraryWindow />);
    await findTile("Grab-it 2.png");
    expect(screen.getByRole("button", { name: "Any time" })).toHaveAttribute("aria-pressed", "true");

    await user.click(screen.getByRole("button", { name: "Today" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Grab-it 2.png" })).not.toBeInTheDocument());
    expect(tile("Grab-it 1.png")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Today" })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.getByRole("button", { name: "Filter by date" })).toHaveTextContent("Any dates");
    expect(screen.getByRole("button", { name: "Filters" })).not.toHaveTextContent("1");
    await user.click(screen.getByRole("button", { name: "Filters" }));

    await user.click(screen.getByRole("button", { name: "Any time" }));
    expect(await findTile("Grab-it 2.png")).toBeInTheDocument();
  });

  it("moves Today and its date filter on when the day changes", async () => {
    const evening = new Date(2026, 2, 7, 23, 59, 50).getTime();
    const morning = new Date(2026, 2, 8, 0, 0, 20).getTime();
    const clock = vi.spyOn(Date, "now").mockReturnValue(evening);
    onTestFinished(() => clock.mockRestore());
    const backend = mockBackend([shot(1, { capturedAt: evening }), shot(2, { capturedAt: morning })]);
    render(<LibraryWindow />);
    await findTile("Grab-it 1.png");
    await user.click(screen.getByRole("button", { name: "Today" }));
    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 1.png"]));

    clock.mockReturnValue(morning);
    fireEvent.focus(window);
    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 2.png"]));
    expect(screen.getByRole("button", { name: "Today" })).toHaveAttribute("aria-pressed", "true");
    expect(searchesOf(backend).pop()).toMatchObject({
      from: new Date(2026, 2, 8).getTime(),
      to: new Date(2026, 2, 9).getTime(),
    });
  });

  it("filters by app, tag and date", async () => {
    vi.spyOn(Date, "now").mockReturnValue(new Date(2026, 10, 14, 12).getTime());
    const backend = mockBackend([
      shot(1, { tags: ["receipts"], capturedAt: new Date(2026, 2, 1, 12).getTime() }),
      shot(2, { app: "code", tags: ["Work"], capturedAt: new Date(2026, 2, 5, 12).getTime() }),
      shot(3, { capturedAt: new Date(2026, 2, 9, 12).getTime() }),
    ]);
    render(<LibraryWindow />);
    await optionsLoaded(backend);

    await user.click(screen.getByRole("button", { name: "Filters" }));
    await user.click(screen.getByRole("button", { name: "Filter by app" }));
    const apps = screen.getByRole("listbox", { name: "Filter by app" });
    expect(within(apps).getByRole("option", { name: "code" })).toBeInTheDocument();
    await user.click(within(apps).getByRole("option", { name: "firefox" }));
    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 3.png", "Grab-it 1.png"]));
    expect(screen.getByText("2 results")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filter by app" })).toHaveTextContent("firefox");

    await user.click(screen.getByRole("button", { name: "Filter by tag" }));
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowUp}{ArrowDown}{Enter}");
    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 1.png"]));
    expect(screen.getByRole("button", { name: "Filter by tag" })).toHaveTextContent("receipts");
    expect(screen.getByRole("button", { name: "Filters" })).toHaveTextContent("2");

    await user.click(screen.getByRole("button", { name: "Clear" }));
    await user.click(screen.getByRole("button", { name: "Filters" }));
    await user.click(screen.getByRole("button", { name: "Filter by date" }));
    fireEvent.change(screen.getByLabelText("Captured from"), { target: { value: "2026-03-05" } });
    fireEvent.change(screen.getByLabelText("Captured to"), { target: { value: "2026-03-05" } });
    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 2.png"]));
    expect(searchesOf(backend).pop()).toEqual({
      text: "",
      app: null,
      tag: null,
      from: new Date(2026, 2, 5).getTime(),
      to: new Date(2026, 2, 6).getTime(),
    });

    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("Captured from")).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Filters" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Filter by date" }));
    await user.click(screen.getByRole("button", { name: "This year" }));
    expect(screen.queryByLabelText("Captured from")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filter by date" })).toHaveTextContent("This year");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Filters" })).not.toBeInTheDocument();
  });

  it("narrows a long list of apps by typing", async () => {
    const apps = ["calc", "code", "figma", "firefox", "gimp", "slack", "steam", "vlc"];
    const backend = mockBackend(apps.map((app, index) => shot(index + 1, { app })));
    render(<LibraryWindow />);
    await optionsLoaded(backend);
    await user.click(screen.getByRole("button", { name: "Filters" }));
    const chip = screen.getByRole("button", { name: "Filter by app" });
    chip.focus();
    await user.keyboard("{ArrowDown}");
    const find = screen.getByRole("searchbox", { name: "Find in filter by app" });
    expect(find).toHaveFocus();
    const offered = () => screen.getAllByRole("option").map((option) => option.textContent);

    await user.type(find, "xyz");
    expect(screen.getByText("No matches")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(chip).toHaveFocus();

    await user.keyboard("{ArrowDown}fi");
    expect(offered()).toEqual(["All apps", "figma", "firefox"]);
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    await waitFor(() => expect(shownTiles()).toEqual(["Grab-it 4.png"]));
    expect(chip).toHaveTextContent("firefox");
    expect(chip).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("option", { name: "firefox" })).toHaveClass("is-active");
    await user.keyboard("{Enter}");
    expect(chip).toHaveTextContent("firefox");
  });

  it("shows the OCR queue while it reads captures", async () => {
    const backend = mockBackend([shot(1)]);
    backend.ocrStatus = { state: "working", pending: 1 };
    render(<LibraryWindow />);

    expect(await screen.findByText("Reading text in 1 capture…")).toBeInTheDocument();
    await settle();

    await send(OCR_STATUS_EVENT, { state: "working", pending: 3 });
    expect(screen.getByText("Reading text in 3 captures…")).toBeInTheDocument();

    await send(OCR_STATUS_EVENT, { state: "idle" });
    expect(screen.queryByText(/Reading text/)).not.toBeInTheDocument();
  });

  it("says when the Library's own database could not be opened, and why", async () => {
    const backend = mockBackend([shot(1)]);
    const opened = render(<LibraryWindow />);
    await waitFor(() => expect(backend.calls.some(({ cmd }) => cmd === "library_unopened")).toBe(true));
    expect(screen.queryByText(/stars, tags and notes don't show/)).not.toBeInTheDocument();
    opened.unmount();

    backend.unopened = "newer";
    const newer = render(<LibraryWindow />);
    const alert = (await screen.findByText(/A newer Grab-it wrote this Library/)).closest("[role=alert]");
    expect(alert).toHaveTextContent("any you add now are lost when Grab-it quits. Update Grab-it to get them back.");
    newer.unmount();

    backend.unopened = "unreadable";
    render(<LibraryWindow />);
    expect(await screen.findByText("Grab-it couldn't open the Library's database.")).toBeInTheDocument();
  });

  it("says to reinstall when the bundled models cannot be loaded", async () => {
    const backend = mockBackend([shot(1)]);
    backend.ocrStatus = {
      state: "failed",
      message: "could not load the text recognition models: text-detection.onnx: not found",
    };
    render(<LibraryWindow />);

    expect(await screen.findByText(/text-detection.onnx: not found/)).toBeInTheDocument();
    expect(screen.getByText(/Reinstall it to restore them/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });
});

describe("LibraryWindow AI descriptions", () => {
  const described = (id: number, overrides: Partial<Shot> = {}) =>
    shot(id, {
      aiDescription: "A Rust compiler error about a borrowed value in main.rs, shown in VS Code",
      aiCategory: "error",
      aiTags: ["rust", "compiler"],
      ...overrides,
    });
  const aiStatus = (overrides: Partial<AiStatus>): AiStatus => ({
    state: "idle",
    done: 0,
    total: 0,
    error: null,
    provider: "claudeCode",
    current: null,
    ...overrides,
  });

  it("shows AI tags with the user's, each removable, and leaves the description to the details", async () => {
    mockBackend([described(1, { tags: ["work"] })]);
    render(<LibraryWindow />);

    const card = await findTile("Grab-it 1.png");
    expect(within(card).getByText("rust")).toHaveClass("tag");
    expect(within(card).queryByText(/A Rust compiler error/)).not.toBeInTheDocument();
    expect(within(card).queryByText("Error / dialog")).not.toBeInTheDocument();

    const details = await openDetails();
    const ai = within(details).getByRole("region", { name: "AI description" });
    expect(within(ai).getByText(/A Rust compiler error about a borrowed value/)).toBeInTheDocument();
    expect(within(ai).queryByText("rust")).not.toBeInTheDocument();
    expect(within(details).getByText("Error / dialog")).toHaveClass("category-chip");
    expect(within(details).getByText("rust")).toHaveClass("tag", "tag-ai");
    expect(within(details).getByText("compiler")).toHaveAttribute("title", "Added by AI");

    await user.click(within(details).getByRole("button", { name: "Remove AI tag rust" }));
    await waitFor(() => expect(within(details).queryByText("rust")).not.toBeInTheDocument());
    expect(within(details).getByText("compiler")).toBeInTheDocument();
    expect(within(details).getByRole("button", { name: "Remove tag work" })).toBeInTheDocument();
  });

  it("filters by category with friendly names", async () => {
    const backend = mockBackend([described(1), described(2, { aiCategory: "receipt" }), shot(3)]);
    render(<LibraryWindow />);
    await findTile("Grab-it 3.png");
    await waitFor(() => expect(callsTo(backend, "library_filter_options").length).toBeGreaterThan(0));
    await user.click(screen.getByRole("button", { name: "Filters" }));
    const chip = screen.getByRole("button", { name: "Filter by category" });
    expect(chip).toHaveTextContent("All categories");
    await user.click(chip);
    const list = screen.getByRole("listbox", { name: "Filter by category" });
    expect(within(list).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "All categories",
      "Error / dialog",
      "Receipt",
    ]);

    await user.click(within(list).getByRole("option", { name: "Error / dialog" }));

    await waitFor(() => expect(screen.getByText("1 result")).toBeInTheDocument());
    expect(tile("Grab-it 1.png")).toBeInTheDocument();
    expect(searchesOf(backend).pop()).toEqual({ text: "", from: null, to: null, app: null, tag: null, category: "error" });

    await user.click(screen.getByRole("button", { name: "Clear" }));
    await waitFor(() => expect(screen.getByText("3 captures")).toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.getByRole("button", { name: "Filter by category" })).toHaveTextContent("All categories");
  });

  it("re-describes a capture and clears its AI description", async () => {
    const backend = mockBackend([described(1)]);
    render(<LibraryWindow />);
    await openTile("Grab-it 1.png");

    await user.click(screen.getByRole("button", { name: "Analyse again" }));
    await waitFor(() => expect(callsTo(backend, "ai_redescribe")).toHaveLength(1));
    expect(callsTo(backend, "ai_redescribe")[0].payload).toEqual({ id: 1 });
    expect(await screen.findByText(/Analysing again/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Clear AI description" }));
    await waitFor(() => expect(callsTo(backend, "ai_clear")[0]?.payload).toEqual({ id: 1 }));
    expect(await screen.findByText("Not described yet.")).toBeInTheDocument();
    const card = tile("Grab-it 1.png");
    expect(within(card).queryByText(/A Rust compiler error/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Clear AI description" })).toBeDisabled();
  });

  it("says to turn AI on when it is off, offering no Analyse again", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiStatus = aiStatus({ state: "off" });
    render(<LibraryWindow />);
    const details = await openDetails();

    expect(await within(details).findByText(/Turn on AI descriptions in Settings/)).toBeInTheDocument();
    expect(within(details).getByRole("button", { name: "Analyse again" })).toBeDisabled();
    expect(screen.queryByText(/Analysing/)).not.toBeInTheDocument();
    expect(labels(await openMenu("Grab-it 1.png"))).not.toContain("Analyse again");
  });

  it("shows progress from the status event, then the error with a hint", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiStatus = { state: "working", done: 2, total: 40, error: null, provider: "claudeCode", current: null };
    render(<LibraryWindow />);

    expect(await screen.findByText("Analysing 3 of 40…")).toBeInTheDocument();
    expect(screen.getByRole("progressbar", { name: "Descriptions" })).toHaveAttribute("value", "2");
    await settle();

    await send(AI_STATUS_EVENT, { state: "working", done: 9, total: 40, error: null });
    expect(screen.getByText("Analysing 10 of 40…")).toBeInTheDocument();

    await act(async () => {
      await emit(AI_STATUS_EVENT, {
        state: "error",
        done: 9,
        total: 40,
        error: "could not reach http://localhost:11434/v1",
      });
    });
    expect(screen.queryByText(/Analysing \d+ of/)).not.toBeInTheDocument();
    expect(screen.getByText(/Could not describe captures: could not reach/)).toBeInTheDocument();
    expect(screen.getByText(/Is the AI endpoint running\?/)).toBeInTheDocument();
    expect(screen.queryByText(/Ollama/)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open Settings" }));
    await waitFor(() => expect(callsTo(backend, "open_target")[0]?.payload).toEqual({ target: "settings" }));

    await send(AI_STATUS_EVENT, { state: "idle", done: 0, total: 0, error: null });
    expect(screen.queryByText(/Could not describe/)).not.toBeInTheDocument();
  });

  it("says which capture was left out once the rest are described", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiStatus = aiStatus({ state: "idle", total: 1, error: "shot.png: Nothing was sent, because the capture could not be drawn with its edits: it took too long" });
    render(<LibraryWindow />);
    expect(await screen.findByText(/^Could not describe shot\.png: Nothing was sent/)).toBeInTheDocument();
    expect(screen.queryByText(/Is the AI endpoint running/)).not.toBeInTheDocument();
  });

  it.each([
    ["Claude Code", "claudeCode", "Claude Code failed: Not logged in · Please run /login", "claude"],
    ["Codex", "codex", "Codex failed: Not logged in. Run `codex login`.", "codex"],
  ] as const)("names %s in the error hint when it describes captures", async (name, provider, error, command) => {
    const backend = mockBackend([shot(1)]);
    backend.aiStatus = aiStatus({ state: "error", total: 1, error, provider });
    render(<LibraryWindow />);
    expect(await screen.findByText(`Could not describe captures: ${error}`)).toBeInTheDocument();
    expect(
      screen.getByText(`Is ${name} installed and signed in? Run ${command} in a terminal to check, or choose another provider in Settings.`),
    ).toBeInTheDocument();
  });

  it("says once that Claude Code now describes captures, until dismissed", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiNotice = true;
    const { unmount } = render(<LibraryWindow />);
    expect(await screen.findByText(/Claude Code now describes your new captures/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Dismiss AI notice" }));

    expect(screen.queryByText(/Claude Code now describes/)).not.toBeInTheDocument();
    await waitFor(() => expect(callsTo(backend, "dismiss_ai_notice")).toHaveLength(1));
    unmount();

    render(<LibraryWindow />);
    await findTile("Grab-it 1.png");
    await settle();
    expect(screen.queryByText(/Claude Code now describes/)).not.toBeInTheDocument();
  });

  it("opens Settings from the notice, which dismisses it", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiNotice = true;
    render(<LibraryWindow />);
    await screen.findByText(/Claude Code now describes your new captures/);

    await user.click(screen.getByRole("button", { name: "Open Settings" }));

    await waitFor(() => expect(callsTo(backend, "open_target")[0]?.payload).toEqual({ target: "settings" }));
    expect(callsTo(backend, "dismiss_ai_notice")).toHaveLength(1);
    expect(screen.queryByText(/Claude Code now describes/)).not.toBeInTheDocument();
  });

  it("shows the notice when Grab-it turns AI on after the Library opened", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiStatus = { state: "off", done: 0, total: 0, error: null, provider: "claudeCode", current: null };
    render(<LibraryWindow />);
    await findTile("Grab-it 1.png");
    await settle();
    expect(screen.queryByText(/Claude Code now describes/)).not.toBeInTheDocument();

    backend.aiNotice = true;
    await send(AI_STATUS_EVENT, { state: "idle", done: 0, total: 0, error: null, provider: "claudeCode", current: null });
    expect(await screen.findByText(/Claude Code now describes your new captures/)).toBeInTheDocument();
  });

  it("names Codex in the notice when Grab-it turned AI on with it", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiNotice = true;
    backend.aiProvider = "codex";
    render(<LibraryWindow />);
    expect(await screen.findByText(/Codex now describes your new captures/)).toBeInTheDocument();
    expect(screen.getByText(/go to OpenAI under your ChatGPT or OpenAI account/)).toBeInTheDocument();
    expect(screen.queryByText(/Claude Code now describes/)).not.toBeInTheDocument();
  });

  it("invites a new user to set up AI integration, opening its settings", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiNotice = true;
    backend.aiEnabled = false;
    backend.aiProvider = null;
    const onOpenSettings = vi.fn();
    render(<LibraryWindow onOpenSettings={onOpenSettings} />);
    expect(await screen.findByText(/Set up AI integration to search captures by what they show/)).toBeInTheDocument();
    expect(screen.getByText(/It stays off until you choose a provider/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Choose a provider" }));

    expect(onOpenSettings).toHaveBeenCalledWith("ai");
    await waitFor(() => expect(callsTo(backend, "dismiss_ai_notice")).toHaveLength(1));
    expect(screen.queryByText(/Set up AI integration/)).not.toBeInTheDocument();
  });

  it("marks the capture being analysed and those queued, and cancels the run", async () => {
    const backend = mockBackend([shot(1), shot(2, { aiWaiting: true }), shot(3)]);
    backend.aiStatus = { state: "working", done: 0, total: 2, error: null, provider: "claudeCode", current: 1 };
    render(<LibraryWindow />);

    const working = await findTile("Grab-it 1.png");
    expect(await within(working).findByText("Analysing…")).toBeInTheDocument();
    expect(within(tile("Grab-it 2.png")).getByText("Queued")).toBeInTheDocument();
    const idle = tile("Grab-it 3.png");
    expect(within(idle).queryByText(/Queued|Analysing/)).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(callsTo(backend, "ai_cancel")).toHaveLength(1));
    await send(AI_STATUS_EVENT, { state: "idle", done: 0, total: 0, error: null, provider: "claudeCode", current: null });
    expect(screen.queryByText(/Analysing/)).not.toBeInTheDocument();
    expect(screen.queryByText("Queued")).not.toBeInTheDocument();
  });

  it("reloads when a run finishes, to show the new descriptions", async () => {
    const backend = mockBackend([shot(1)]);
    backend.aiStatus = { state: "working", done: 0, total: 1, error: null, provider: "claudeCode", current: null };
    render(<LibraryWindow />);
    expect(await screen.findByText("Analysing 1 of 1…")).toBeInTheDocument();
    await settle();

    backend.shots = [described(1)];
    await send(AI_STATUS_EVENT, { state: "idle", done: 1, total: 1, error: null });

    const card = tile("Grab-it 1.png");
    expect(await within(card).findByText("rust")).toBeInTheDocument();
    expect(screen.queryByText(/Analysing/)).not.toBeInTheDocument();
  });
});
