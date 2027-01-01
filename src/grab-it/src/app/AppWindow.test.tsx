import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { beforeEach, describe, expect, it } from "vitest";
import AppWindow from "./AppWindow";
import { viewFromHash } from "./api";
import { routeFromHash } from "../routes";
import type { LibraryStorage_Serialize, Shot_Serialize, UpdateChannel, UpdateInfo_Serialize, UpdateStatus_Serialize } from "./bindings";
import { mockCommands, type CommandHandlers } from "../test/mockCommands";
import { testSettings } from "../test/settingsFixture";

const SETTINGS = testSettings({
  hotkeys: {
    allInOne: "Cmd+Shift+A",
    region: "Cmd+Shift+2",
    window: "Cmd+Shift+W",
    screen: "Cmd+Shift+F",
    text: "Cmd+Shift+1",
    colour: "Cmd+Shift+9",
    library: "Cmd+Shift+0",
    steps: "Cmd+Shift+8",
    scroll: "",
    record: "",
    recordPause: "",
    recordStop: "",
  },
});

const UPDATE: UpdateInfo_Serialize = {
  current: "0.2.1",
  version: "0.3.0",
  date: "2026-11-12T09:00:00Z",
  changes: [
    { version: "0.3.0", items: ["Settings opens as a dialog", "AI adds short tags"] },
    { version: "0.2.2", items: ["Keeps permissions across updates"] },
  ],
};

function backend({
  update = { state: "idle", current: "0.2.1" },
  storage = null,
  capture = (): null => null,
  whenAskedForUpdate = () => Promise.resolve(),
  ...handlers
}: {
  update?: UpdateStatus_Serialize;
  storage?: LibraryStorage_Serialize | null;
  capture?: () => null;
  whenAskedForUpdate?: () => Promise<void>;
} & CommandHandlers = {}) {
  let channel: UpdateChannel = "stable";
  const settings = () => ({ ...SETTINGS, updateChannel: channel });
  return mockCommands(
    {
      effective_hotkeys: () => ({ allInOne: "⌘⇧A", region: "⌘⇧2", window: "⌘⇧W" }),
      get_settings: () => settings(),
      set_update_channel: (args) => {
        channel = args.channel;
        return settings();
      },
      library_sidebar: () => ({
        total: 3,
        apps: [
          { name: "Chrome", count: 2 },
          { name: "Ghostty", count: 1 },
        ],
        tags: [{ name: "rust", count: 2 }],
        recordings: 1,
      }),
      update_status: () => whenAskedForUpdate().then(() => update),
      hub_capture: () => capture(),
      library_storage: () => {
        if (!storage) throw "Storage could not be measured";
        return storage;
      },
      library_filter_options: () => ({ apps: ["Chrome", "Ghostty"], tags: [], categories: [] }),
      library_list: () => ({ shots: [], offset: 0, total: 0 }),
      library_search: () => ({ hits: [], offset: 0, total: 0 }),
      ocr_status: () => ({ state: "idle" }),
      ai_status: () => ({ state: "idle", done: 0, total: 0, error: null, provider: "endpoint", current: null }),
      ...handlers,
    },
    { shouldMockEvents: true, otherwise: () => null },
  );
}

let user: UserEvent;
beforeEach(() => {
  user = userEvent.setup({ delay: null });
});

function pictureShot(overrides: Partial<Shot_Serialize> = {}): Shot_Serialize {
  return {
    id: 1, path: "/shots/one.png", fileName: "one.png", thumbPath: "/thumbs/one.png", capturedAt: 0, mode: "region", app: "Chrome",
    windowTitle: null, width: 8, height: 6, tags: [], notes: "", aiDescription: null, aiCategory: null, aiTags: [], aiWaiting: false,
    kind: "image", durationMs: null, bytes: 10, keep: false, editedAt: null, thumbStale: false,
    ...overrides,
  };
}

describe("AppWindow", () => {
  it("shows the library, the capture button, the version and the sidebar's parts", async () => {
    backend();
    render(<AppWindow />);
    const capture = screen.getByRole("button", { name: "New capture" });
    expect(screen.getByRole("heading", { name: "All captures" })).toBeInTheDocument();
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    await waitFor(() => expect(capture).toHaveTextContent("⌘⇧2"));
    const scroll = (await screen.findByRole("button", { name: "Chrome" })).closest(".sidebar-scroll");
    expect(scroll).toContainElement(screen.getByRole("button", { name: "rust" }));
    expect(scroll).not.toContainElement(screen.getByRole("button", { name: "All captures" }));
    expect(scroll).not.toContainElement(screen.getByRole("button", { name: "Settings" }));
    expect(screen.getByRole("button", { name: "Settings" })).toHaveTextContent("Ctrl+,");
  });

  it("lists the apps captures came from and filters by one", async () => {
    const calls = backend();
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "Chrome" }));
    expect(screen.getByRole("heading", { name: "Chrome" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Chrome" })).toHaveAttribute("aria-current", "page");
    await waitFor(() =>
      expect(calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes("Chrome"))).toBe(
        true,
      ),
    );
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.queryByRole("button", { name: /Filter by app/ })).not.toBeInTheDocument();
  });

  it("offers the app and type filters until the sidebar picks one", async () => {
    const calls = backend();
    render(<AppWindow />);
    await screen.findByRole("button", { name: "Chrome" });
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.getByRole("button", { name: "Filter by app" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Filter by type" }));
    await user.click(screen.getByRole("option", { name: "Screenshots" }));
    await waitFor(() =>
      expect(calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes('"kind":"image"'))).toBe(true),
    );
    expect(screen.getByRole("button", { name: "Filter by type" })).toHaveTextContent("Screenshots");
  });

  it("shows a tag in the sidebar as soon as it is added", async () => {
    let tags: string[] = [];
    const shot = () => pictureShot({ tags });
    backend({
      library_sidebar: () => ({ total: 1, apps: [], tags: tags.map((name) => ({ name, count: 1 })), recordings: 0 }),
      library_list: () => ({ shots: [shot()], offset: 0, total: 1 }),
      library_text: () => ({ state: "read", text: "" }),
      library_set_tags: (args) => {
        tags = args.tags;
        return shot();
      },
    });
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "one.png" }));
    await user.type(screen.getByLabelText("Tags"), "urgent{Enter}");
    const sidebar = screen.getByRole("button", { name: "All captures" }).closest("nav, aside") as HTMLElement;
    expect(await within(sidebar).findByRole("button", { name: "urgent" })).toBeInTheDocument();
  });

  it("filters by a tag from the sidebar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "rust" }));
    expect(screen.getByRole("heading", { name: "Tagged rust" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "rust" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(() =>
      expect(calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes('"tag":"rust"'))).toBe(
        true,
      ),
    );
    await user.click(screen.getByRole("button", { name: "All captures" }));
    expect(screen.getByRole("button", { name: "rust" })).toHaveAttribute("aria-pressed", "false");
  });

  it("shows only recordings from the sidebar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "Recordings" }));
    expect(screen.getByRole("heading", { name: "Recordings" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Recordings" })).toHaveAttribute("aria-current", "page");
    await waitFor(() =>
      expect(
        calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes('"kind":"recording"')),
      ).toBe(true),
    );
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.queryByRole("button", { name: "Filter by type" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Filters" }));
    await user.click(screen.getByRole("button", { name: "Chrome" }));
    expect(screen.getByRole("button", { name: "Recordings" })).not.toHaveAttribute("aria-current");
  });

  it("opens Settings in a dialog, a page at a time", async () => {
    backend();
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("heading", { level: 1, name: "General" })).toBeInTheDocument();
    expect(await within(dialog).findByDisplayValue("/home/me/Pictures/Grab-it")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Hotkeys" }));
    expect(within(dialog).getByRole("heading", { level: 1, name: "Hotkeys" })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Close Settings" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("closes only the Keep confirmation with Escape, leaving Settings open", async () => {
    const usage = { count: 86, bytes: 4_000_000_000 };
    const calls = backend({
      storage: {
        image: usage,
        gif: usage,
        video: usage,
        disk: null,
        due: { image: usage, gif: usage, video: { count: 72, bytes: 3_900_000_000 } },
        unproven: 0,
        failed: 0,
      },
    });
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const settings = screen.getByRole("dialog", { name: "Settings" });
    await user.click(within(settings).getByRole("button", { name: "Storage" }));
    const videos = await within(settings).findByLabelText("Videos");
    await waitFor(() => expect(videos).toBeEnabled());

    await user.selectOptions(videos, "For 1 week");
    await screen.findByRole("dialog", { name: "Keep videos for 1 week?" });
    await user.keyboard("{Escape}");

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Keep videos for 1 week?" })).not.toBeInTheDocument());
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    expect(within(settings).getByRole("heading", { level: 1, name: "Storage" })).toBeInTheDocument();
    expect(calls.map((call) => call.cmd)).not.toContain("set_retention");
  });

  it("opens Settings on its Storage page from the Library's storage popover", async () => {
    const none = { count: 0, bytes: 0 };
    backend({
      storage: { image: none, gif: none, video: none, disk: null, due: { image: none, gif: none, video: none }, unproven: 0, failed: 0 },
    });
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: /0 captures/ }));
    const popover = screen.getByRole("dialog", { name: "Storage" });
    await user.click(within(popover).getByRole("button", { name: "Storage settings…" }));

    expect(screen.queryByRole("dialog", { name: "Storage" })).not.toBeInTheDocument();
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("heading", { level: 1, name: "Storage" })).toBeInTheDocument();
  });

  it("leaves Ctrl+comma to a hotkey field recording it, and keeps the open Settings page", async () => {
    backend();
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const dialog = within(screen.getByRole("dialog", { name: "Settings" }));
    await user.click(dialog.getByRole("button", { name: "Hotkeys" }));
    const field = await dialog.findByLabelText("Window");
    field.focus();
    fireEvent.keyDown(field, { key: ",", code: "Comma", ctrlKey: true, shiftKey: true });
    const recorded = (field as HTMLInputElement).value;
    expect(recorded).toMatch(/,|Comma/);
    fireEvent.keyDown(dialog.getByRole("button", { name: "Hotkeys" }), { key: ",", ctrlKey: true });
    expect(dialog.getByRole("button", { name: "Hotkeys" })).toHaveAttribute("aria-current", "page");
    expect(dialog.getByLabelText("Window")).toHaveValue(recorded);
  });

  it("opens Settings with the comma key of a Russian layout", async () => {
    backend();
    render(<AppWindow />);
    fireEvent.keyDown(document.body, { key: "б", code: "Comma", ctrlKey: true });
    expect(await screen.findByRole("dialog", { name: "Settings" })).toBeInTheDocument();
  });

  it("opens Settings with Cmd+comma and closes it with Escape", async () => {
    backend();
    render(<AppWindow />);
    await user.keyboard("{Meta>},{/Meta}");
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("steps the text size with Cmd+plus, Cmd+minus and Cmd+0", async () => {
    const calls = backend();
    render(<AppWindow />);
    await user.keyboard("{Meta>}={/Meta}");
    await user.keyboard("{Meta>}{Shift>}+{/Shift}{/Meta}");
    await user.keyboard("{Control>}-{/Control}");
    await user.keyboard("{Meta>}0{/Meta}");
    await user.keyboard("=-0");
    await waitFor(() =>
      expect(calls.filter((call) => call.cmd === "step_text_size").map((call) => call.payload)).toEqual([
        { step: "bigger" },
        { step: "bigger" },
        { step: "smaller" },
        { step: "reset" },
      ]),
    );
  });

  it("starts with the welcome the tray asked for, over the library, and opens it again from the sidebar", async () => {
    backend();
    render(<AppWindow initialView="welcome" />);
    const dialog = screen.getByRole("dialog", { name: "Welcome to Grab-it" });
    expect(screen.getByRole("heading", { name: "All captures" })).toBeInTheDocument();
    await user.click(await within(dialog).findByRole("button", { name: "Get started" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Shortcuts and tips" }));
    const again = screen.getByRole("dialog", { name: "Welcome to Grab-it" });
    await user.click(await within(again).findByRole("button", { name: "Get started" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("opens Settings at AI integration for the ai-settings view, at start and when asked", async () => {
    backend();
    const { unmount } = render(<AppWindow initialView="ai-settings" />);
    const started = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(started).getByRole("heading", { level: 1, name: "AI integration" })).toBeInTheDocument();
    unmount();

    render(<AppWindow />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await act(() => emit("main-navigate", "ai-settings"));
    const asked = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(asked).getByRole("heading", { level: 1, name: "AI integration" })).toBeInTheDocument();
  });

  it("starts captures from the title bar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "New capture" }));
    await user.click(screen.getByRole("button", { name: "More captures" }));
    await user.click(screen.getByRole("menuitem", { name: "Record" }));
    await user.click(screen.getByRole("button", { name: "More captures" }));
    await user.click(screen.getByRole("menuitem", { name: "Scrolling capture" }));
    const captures = calls.filter(({ cmd }) => cmd === "hub_capture").map(({ payload }) => (payload as { kind: string }).kind);
    expect(captures).toEqual(["region", "record", "scroll"]);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("says why a capture did not start, until it is dismissed", async () => {
    backend({
      capture: () => {
        throw "Screen recording is not allowed";
      },
    });
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "New capture" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Screen recording is not allowed");
    await user.click(within(alert).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("moves through More captures with the arrow keys, Home and End, around both ends", async () => {
    backend();
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "More captures" }));
    const items = screen.getAllByRole("menuitem");
    const last = items.length - 1;
    for (const [key, index] of [["ArrowUp", last], ["ArrowDown", 0], ["End", last], ["ArrowUp", last - 1], ["Home", 0]] as const) {
      await user.keyboard(`{${key}}`);
      expect(items[index]).toHaveFocus();
    }
  });

  it("closes only the open menu with Escape, keeping the details and giving the focus back", async () => {
    backend({
      library_list: () => ({ shots: [pictureShot()], offset: 0, total: 1 }),
      library_text: () => ({ state: "read", text: "" }),
    });
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "one.png" }));
    for (const name of ["More captures", "Filters"]) {
      const opener = screen.getByRole("button", { name });
      await user.click(opener);
      await user.keyboard("{Escape}");
      expect(opener).toHaveAttribute("aria-expanded", "false");
      expect(opener).toHaveFocus();
      expect(screen.getByLabelText("Capture details")).toBeInTheDocument();

      await user.click(opener);
      (document.activeElement as HTMLElement).blur();
      await user.keyboard("{Escape}");
      expect(opener).toHaveAttribute("aria-expanded", "false");
      expect(screen.getByLabelText("Capture details")).toBeInTheDocument();
    }
    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("Capture details")).not.toBeInTheDocument();
  });

  it("starts a menu item clicked where a click does not focus the button, as on macOS", async () => {
    const calls = backend();
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "More captures" }));
    const first = screen.getByRole("menuitem", { name: /^Capture & record…/ });
    expect(first).toHaveFocus();
    fireEvent.blur(first, { relatedTarget: null });
    expect(screen.getByRole("menu")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("menuitem", { name: /^Capture window/ }));
    const captures = calls.filter(({ cmd }) => cmd === "hub_capture").map(({ payload }) => (payload as { kind: string }).kind);
    await waitFor(() => expect(captures).toEqual(["window"]));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("closes More captures when focus moves out of it", async () => {
    backend();
    render(<AppWindow />);
    await user.click(screen.getByRole("button", { name: "More captures" }));
    const first = screen.getByRole("menuitem", { name: /^Capture & record…/ });
    fireEvent.blur(first, { relatedTarget: screen.getByRole("button", { name: "Shortcuts and tips" }) });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("opens the chooser from More captures and refreshes shortcuts while the menu is open", async () => {
    const calls = backend();
    render(<AppWindow />);
    const more = screen.getByRole("button", { name: "More captures" });
    more.focus();
    await user.keyboard("{Enter}");
    const chooser = screen.getByRole("menuitem", { name: /^Capture & record…/ });
    await waitFor(() => expect(chooser).toHaveTextContent("⌘⇧A"));
    expect(chooser).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    const captureWindow = screen.getByRole("menuitem", { name: /^Capture window/ });
    expect(captureWindow).toHaveFocus();
    expect(captureWindow).toHaveTextContent("⌘⇧W");
    expect(screen.getByRole("menuitem", { name: "Capture screen" })).toBeInTheDocument();
    await act(() => emit("effective-hotkeys-changed", { allInOne: "Ctrl+Alt+A" }));
    expect(chooser).toHaveTextContent("Ctrl+Alt+A");
    await user.keyboard("{Escape}");
    expect(more).toHaveFocus();
    await user.keyboard("{Enter}{Enter}");
    expect(calls.filter(({ cmd }) => cmd === "hub_capture").map(({ payload }) => payload)).toEqual([
      { kind: "allInOne", delaySeconds: null, monitor: null },
    ]);
  });

  it("shows the Edge badge once Settings switches to Edge", async () => {
    const calls = backend();
    render(<AppWindow />);
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    expect(screen.queryByText("Edge")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Settings" }));
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    const channel = await within(dialog).findByRole("combobox", { name: "Update channel" });
    await waitFor(() => expect(channel).toBeEnabled());
    expect(channel).toHaveValue("stable");
    await user.selectOptions(channel, "Edge");
    await waitFor(() => expect(channel).toHaveValue("edge"));
    expect(calls.find(({ cmd }) => cmd === "set_update_channel")?.payload).toEqual({ channel: "edge" });
    await user.click(within(dialog).getByRole("button", { name: "Close Settings" }));

    expect(await screen.findByText("Edge")).toHaveClass("version-channel");
  });

  it("checks for updates from the sidebar, once at a time", async () => {
    const calls = backend();
    render(<AppWindow />);
    await screen.findByText("v0.2.1");
    await user.click(screen.getByRole("button", { name: "Check for updates" }));
    expect(calls.filter(({ cmd }) => cmd === "update_check")).toHaveLength(1);
    await act(() => emit("update-status", { status: { state: "checking", current: "0.2.1" }, show: false }));
    expect(screen.getByRole("button", { name: "Checking for updates" })).toBeDisabled();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("says in the sidebar that a check it started by itself failed, and opens the reason", async () => {
    backend({ update: { state: "failed", current: "0.2.1", info: null, message: "The server did not answer" } });
    const { container } = render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "Check failed" }));
    expect(within(screen.getByRole("dialog", { name: "Updates" })).getByText("The server did not answer")).toBeInTheDocument();
    expect(container.querySelector(".version-dot")).toHaveClass("is-failed");
    await act(() => emit("update-status", { status: { state: "upToDate", current: "0.2.1", checkedAt: 1 }, show: false }));
    expect(screen.queryByRole("button", { name: "Check failed" })).not.toBeInTheDocument();
    expect(container.querySelector(".version-dot")).not.toHaveClass("is-failed");
  });

  it("shows a waiting update in the sidebar and installs it from the dialog", async () => {
    const calls = backend({ update: { state: "available", info: UPDATE, declined: false } });
    render(<AppWindow />);
    expect(await screen.findByText("Update available")).toBeInTheDocument();
    expect(screen.getByText("Version 0.3.0")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "View" }));
    const dialog = screen.getByRole("dialog", { name: "Updates" });
    expect(within(dialog).getByText("Grab-it 0.3.0 is available")).toBeInTheDocument();
    expect(within(dialog).getByText("Settings opens as a dialog")).toBeInTheDocument();
    expect(within(dialog).getByRole("region", { name: "Changes in 0.2.2" })).toHaveTextContent("Keeps permissions");

    await user.click(within(dialog).getByRole("button", { name: "Install and restart" }));
    expect(calls.some(({ cmd }) => cmd === "update_install")).toBe(true);
  });

  it("says Later without installing", async () => {
    const calls = backend({ update: { state: "available", info: UPDATE, declined: false } });
    render(<AppWindow />);
    await user.click(await screen.findByRole("button", { name: "View" }));
    await user.click(screen.getByRole("button", { name: "Later" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(calls.some(({ cmd }) => cmd === "update_later")).toBe(true);
    expect(calls.some(({ cmd }) => cmd === "update_install")).toBe(false);
  });

  it("shows the result of a check that ended before the window was ready", async () => {
    backend({ update: { state: "failed", current: "0.2.1", info: null, message: "The server did not answer" } });
    render(<AppWindow initialView="updates" />);
    const dialog = await screen.findByRole("dialog", { name: "Updates" });
    expect(within(dialog).getByText("Couldn't check for updates")).toBeInTheDocument();
  });

  it("keeps a report that arrives while it asks for the update status", async () => {
    backend({
      whenAskedForUpdate: () =>
        emit("update-status", { status: { state: "upToDate", current: "0.2.1", checkedAt: 1 }, show: true }),
    });
    render(<AppWindow />);
    const dialog = await screen.findByRole("dialog", { name: "Updates" });
    await act(async () => {});
    expect(within(dialog).getByText("Grab-it is up to date")).toBeInTheDocument();
  });

  it("opens the Updates dialog when a check the user asked for reports back", async () => {
    backend();
    render(<AppWindow />);
    await screen.findByText("v0.2.1");
    await act(async () => {
      await emit("update-status", { status: { state: "upToDate", current: "0.2.1", checkedAt: 1 }, show: true });
    });
    const dialog = screen.getByRole("dialog", { name: "Updates" });
    expect(within(dialog).getByText("Grab-it is up to date")).toBeInTheDocument();
    expect(screen.queryByText("Up to date")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Check for updates" })).toBeEnabled();

    await act(async () => {
      await emit("update-status", {
        status: { state: "installing", info: UPDATE, downloaded: 5_000_000, total: 20_000_000 },
        show: true,
      });
    });
    expect(screen.getByText("Installing Grab-it 0.3.0")).toBeInTheDocument();
    expect(screen.getByRole("progressbar", { name: "Download" })).toHaveAttribute("aria-valuenow", "25");
    expect(screen.getByText("5.0 of 20.0 MB")).toBeInTheDocument();
  });

  it("leaves Settings open while an update downloads", async () => {
    backend();
    render(<AppWindow />);
    const installing = (downloaded: number, show: boolean) =>
      act(() => emit("update-status", { status: { state: "installing", info: UPDATE, downloaded, total: 20_000_000 }, show }));
    await screen.findByText("v0.2.1");
    await installing(0, true);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await installing(5_000_000, false);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^Settings/ }));
    await installing(10_000_000, false);
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    expect(screen.getByText("50% downloaded")).toBeInTheDocument();
  });

  it.each([
    {
      failed: "a check",
      info: null,
      title: "Couldn't check for updates",
      lead: "Check your connection and try again.",
      again: "update_check",
    },
    {
      failed: "an install",
      info: UPDATE,
      title: "Couldn't update Grab-it",
      lead: "Grab-it 0.3.0 did not install. You still have 0.2.1.",
      again: "update_install",
    },
  ])("says why $failed failed, and tries that again", async ({ info, title, lead, again }) => {
    const calls = backend();
    render(<AppWindow />);
    await screen.findByText("v0.2.1");
    const status: UpdateStatus_Serialize = { state: "failed", current: "0.2.1", info, message: "The server did not answer" };
    await act(() => emit("update-status", { status, show: true }));
    const dialog = screen.getByRole("dialog", { name: "Updates" });
    for (const text of [title, lead, "The server did not answer"]) expect(within(dialog).getByText(text)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    expect(calls.map(({ cmd }) => cmd).filter((cmd) => cmd === "update_check" || cmd === "update_install")).toEqual([again]);
  });

  it("keeps Tab inside an open dialog, and closes it with a press outside it", async () => {
    backend({ update: { state: "available", info: UPDATE, declined: false } });
    render(<AppWindow />);
    const view = await screen.findByRole("button", { name: "View" });
    await user.click(view);
    const later = screen.getByRole("button", { name: "Later" });
    const install = screen.getByRole("button", { name: "Install and restart" });
    expect(install).toHaveFocus();
    await user.tab();
    expect(later).toHaveFocus();
    await user.tab({ shift: true });
    expect(install).toHaveFocus();

    const dialog = screen.getByRole("dialog", { name: "Updates" });
    fireEvent.pointerDown(dialog);
    expect(dialog).toBeInTheDocument();
    fireEvent.pointerDown(dialog.parentElement as HTMLElement);
    expect(dialog).not.toBeInTheDocument();
    expect(view).toHaveFocus();
  });
});

describe("viewFromHash", () => {
  it.each([
    ["#/app", "library"],
    ["#/app/library", "library"],
    ["#/app/settings", "settings"],
    ["#/app/ai-settings", "ai-settings"],
    ["#/app/updates", "updates"],
    ["#/app/welcome", "welcome"],
    ["#/app/nowhere", "library"],
  ] as const)("maps %j to %s", (hash, view) => {
    expect(viewFromHash(hash)).toBe(view);
    expect(routeFromHash(hash)).toBe("app");
  });
});
