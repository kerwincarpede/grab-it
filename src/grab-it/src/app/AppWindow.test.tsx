import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { describe, expect, it } from "vitest";
import AppWindow from "./AppWindow";
import { viewFromHash } from "./api";
import App from "../App";
import { routeFromHash } from "../routes";
import type { LibraryStorage_Serialize, UpdateChannel, UpdateInfo_Serialize, UpdateStatus_Serialize } from "./bindings";
import { mockCommands } from "../test/mockCommands";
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

/** A backend with two apps and no captures; records every call. */
function backend({
  update = { state: "idle", current: "0.2.1" } as UpdateStatus_Serialize,
  /** Null: the library cannot measure its sizes. */
  storage = null as LibraryStorage_Serialize | null,
  updateChannel = "stable" as UpdateChannel,
} = {}) {
  let channel = updateChannel;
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
      update_status: () => update,
      library_storage: () => {
        if (!storage) throw "Storage could not be measured";
        return storage;
      },
      library_filter_options: () => ({ apps: ["Chrome", "Ghostty"], tags: [], categories: [] }),
      library_list: () => ({ shots: [], offset: 0, total: 0 }),
      library_search: () => ({ hits: [], offset: 0, total: 0 }),
      ocr_status: () => ({ state: "idle" }),
      ai_status: () => ({ state: "idle", done: 0, total: 0, error: null, provider: "endpoint", current: null }),
    },
    { shouldMockEvents: true, otherwise: () => null },
  );
}

describe("AppWindow", () => {
  it("shows the library with the capture button and the version", async () => {
    backend();
    render(<AppWindow />);
    const capture = screen.getByRole("button", { name: "New capture" });
    expect(screen.getByRole("heading", { name: "All captures" })).toBeInTheDocument();
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    // The region hotkey shows on the button, but is not part of its name.
    await waitFor(() => expect(capture).toHaveTextContent("⌘⇧2"));
  });

  it("lists the apps captures came from and filters by one", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Chrome" }));
    expect(screen.getByRole("heading", { name: "Chrome" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Chrome" })).toHaveAttribute("aria-current", "page");
    await waitFor(() =>
      expect(calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes("Chrome"))).toBe(
        true,
      ),
    );
    // The filter menu leaves the app to the sidebar.
    await userEvent.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.queryByRole("button", { name: /Filter by app/ })).not.toBeInTheDocument();
  });

  it("scrolls apps and tags between the fixed places and the sidebar foot", async () => {
    backend();
    render(<AppWindow />);
    const app = await screen.findByRole("button", { name: "Chrome" });
    const scroll = app.closest(".sidebar-scroll");
    expect(scroll).not.toBeNull();
    expect(scroll).toContainElement(screen.getByRole("button", { name: "rust" }));
    expect(scroll).not.toContainElement(screen.getByRole("button", { name: "All captures" }));
    expect(scroll).not.toContainElement(screen.getByRole("button", { name: /^Settings/ }));
  });

  it("filters by a tag from the sidebar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "rust" }));
    expect(screen.getByRole("heading", { name: "Tagged rust" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "rust" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(() =>
      expect(calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes('"tag":"rust"'))).toBe(
        true,
      ),
    );
    await userEvent.click(screen.getByRole("button", { name: "All captures" }));
    expect(screen.getByRole("button", { name: "rust" })).toHaveAttribute("aria-pressed", "false");
  });

  it("shows only recordings from the sidebar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Recordings" }));
    expect(screen.getByRole("heading", { name: "Recordings" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Recordings" })).toHaveAttribute("aria-current", "page");
    await waitFor(() =>
      expect(
        calls.some(({ cmd, payload }) => cmd === "library_search" && JSON.stringify(payload).includes('"kind":"recording"')),
      ).toBe(true),
    );
    // The filter menu leaves the type to the sidebar.
    await userEvent.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.queryByRole("button", { name: "Filter by type" })).not.toBeInTheDocument();

    // Picking an app shows its captures and recordings alike.
    await userEvent.click(screen.getByRole("button", { name: "Filters" }));
    await userEvent.click(screen.getByRole("button", { name: "Chrome" }));
    expect(screen.getByRole("button", { name: "Recordings" })).not.toHaveAttribute("aria-current");
  });

  it("opens Settings in a dialog, a page at a time", async () => {
    backend();
    render(<AppWindow />);
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("heading", { level: 1, name: "General" })).toBeInTheDocument();
    expect(await within(dialog).findByDisplayValue("/home/me/Pictures/Grab-it")).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Hotkeys" }));
    expect(within(dialog).getByRole("heading", { level: 1, name: "Hotkeys" })).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Close Settings" }));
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
      },
    });
    render(<AppWindow />);
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    const settings = screen.getByRole("dialog", { name: "Settings" });
    await userEvent.click(within(settings).getByRole("button", { name: "Storage" }));
    const videos = await within(settings).findByLabelText("Videos");
    await waitFor(() => expect(videos).toBeEnabled());

    await userEvent.selectOptions(videos, "For 1 week");
    await screen.findByRole("dialog", { name: "Keep videos for 1 week?" });
    await userEvent.keyboard("{Escape}");

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Keep videos for 1 week?" })).not.toBeInTheDocument());
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    expect(within(settings).getByRole("heading", { level: 1, name: "Storage" })).toBeInTheDocument();
    expect(calls.map((call) => call.cmd)).not.toContain("set_retention");
  });

  it("opens Settings on its Storage page from the Library's storage popover", async () => {
    const none = { count: 0, bytes: 0 };
    backend({
      storage: { image: none, gif: none, video: none, disk: null, due: { image: none, gif: none, video: none } },
    });
    render(<AppWindow />);
    await userEvent.click(await screen.findByRole("button", { name: /0 captures/ }));
    const popover = screen.getByRole("dialog", { name: "Storage" });
    await userEvent.click(within(popover).getByRole("button", { name: "Storage settings…" }));

    expect(screen.queryByRole("dialog", { name: "Storage" })).not.toBeInTheDocument();
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(within(dialog).getByRole("heading", { level: 1, name: "Storage" })).toBeInTheDocument();
  });

  it("opens Settings with Cmd+comma and closes it with Escape", async () => {
    backend();
    render(<AppWindow />);
    await userEvent.keyboard("{Meta>},{/Meta}");
    expect(screen.getByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("steps the text size with Cmd+plus, Cmd+minus and Cmd+0", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.keyboard("{Meta>}={/Meta}");
    await userEvent.keyboard("{Meta>}{Shift>}+{/Shift}{/Meta}");
    await userEvent.keyboard("{Control>}-{/Control}");
    await userEvent.keyboard("{Meta>}0{/Meta}");
    // Without the modifier the keys are just typing.
    await userEvent.keyboard("=-0");
    await waitFor(() =>
      expect(calls.filter((call) => call.cmd === "step_text_size").map((call) => call.payload)).toEqual([
        { step: "bigger" },
        { step: "bigger" },
        { step: "smaller" },
        { step: "reset" },
      ]),
    );
  });

  it("starts with the welcome the tray asked for, over the library", async () => {
    backend();
    render(<AppWindow initialView="welcome" />);
    const dialog = screen.getByRole("dialog", { name: "Welcome to Grab-it" });
    expect(screen.getByRole("heading", { name: "All captures" })).toBeInTheDocument();
    await userEvent.click(await within(dialog).findByRole("button", { name: "Get started" }));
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
    // The editor's Open AI integration reaches an open window this way.
    await act(() => emit("main-navigate", "ai-settings"));
    const asked = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(asked).getByRole("heading", { level: 1, name: "AI integration" })).toBeInTheDocument();
  });

  it("opens Shortcuts and tips from the sidebar", async () => {
    backend();
    render(<AppWindow />);
    await userEvent.click(screen.getByRole("button", { name: "Shortcuts and tips" }));
    expect(screen.getByRole("dialog", { name: "Welcome to Grab-it" })).toBeInTheDocument();
  });

  it("starts captures from the title bar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.click(screen.getByRole("button", { name: "New capture" }));
    await userEvent.click(screen.getByRole("button", { name: "More captures" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Record" }));
    await userEvent.click(screen.getByRole("button", { name: "More captures" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Scrolling capture" }));
    const captures = calls.filter(({ cmd }) => cmd === "hub_capture").map(({ payload }) => (payload as { kind: string }).kind);
    expect(captures).toEqual(["region", "record", "scroll"]);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("starts a menu item clicked where a click does not focus the button, as on macOS", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.click(screen.getByRole("button", { name: "More captures" }));
    const first = screen.getByRole("menuitem", { name: /^Capture & record…/ });
    expect(first).toHaveFocus();
    // WebKit on macOS blurs the focused item on mouse-down without focusing the pressed one.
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
    await userEvent.click(screen.getByRole("button", { name: "More captures" }));
    const first = screen.getByRole("menuitem", { name: /^Capture & record…/ });
    fireEvent.blur(first, { relatedTarget: screen.getByRole("button", { name: "Shortcuts and tips" }) });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("opens the chooser from More captures and refreshes shortcuts while the menu is open", async () => {
    const calls = backend();
    render(<AppWindow />);
    const more = screen.getByRole("button", { name: "More captures" });
    more.focus();
    await userEvent.keyboard("{Enter}");
    const chooser = screen.getByRole("menuitem", { name: /^Capture & record…/ });
    await waitFor(() => expect(chooser).toHaveTextContent("⌘⇧A"));
    expect(chooser).toHaveFocus();
    await userEvent.keyboard("{ArrowDown}");
    const captureWindow = screen.getByRole("menuitem", { name: /^Capture window/ });
    expect(captureWindow).toHaveFocus();
    expect(captureWindow).toHaveTextContent("⌘⇧W");
    expect(screen.getByRole("menuitem", { name: "Capture screen" })).toBeInTheDocument();
    await act(() => emit("effective-hotkeys-changed", { allInOne: "Ctrl+Alt+A" }));
    expect(chooser).toHaveTextContent("Ctrl+Alt+A");
    await userEvent.keyboard("{Escape}");
    expect(more).toHaveFocus();
    await userEvent.keyboard("{Enter}{Enter}");
    expect(calls.filter(({ cmd }) => cmd === "hub_capture").map(({ payload }) => payload)).toEqual([
      { kind: "allInOne", delaySeconds: null, monitor: null },
    ]);
  });

  it("shows no channel by the version on Stable", async () => {
    const calls = backend({ updateChannel: "stable" });
    render(<AppWindow />);
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    await waitFor(() => expect(calls.some(({ cmd }) => cmd === "get_settings")).toBe(true));
    expect(screen.queryByText("Edge")).not.toBeInTheDocument();
  });

  it("shows an Edge badge by the version on Edge", async () => {
    backend({ updateChannel: "edge" });
    render(<AppWindow />);
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    expect(await screen.findByText("Edge")).toHaveClass("version-channel");
  });

  it("shows the Edge badge once Settings switches to Edge", async () => {
    const calls = backend();
    render(<AppWindow />);
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    expect(screen.queryByText("Edge")).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    const channel = await within(dialog).findByRole("combobox", { name: "Update channel" });
    await waitFor(() => expect(channel).toBeEnabled());
    expect(channel).toHaveValue("stable");
    await userEvent.selectOptions(channel, "Edge");
    await waitFor(() => expect(channel).toHaveValue("edge"));
    expect(calls.find(({ cmd }) => cmd === "set_update_channel")?.payload).toEqual({ channel: "edge" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Close Settings" }));

    expect(await screen.findByText("Edge")).toHaveClass("version-channel");
  });

  it("checks for updates from the sidebar", async () => {
    const calls = backend();
    render(<AppWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Check for updates" }));
    expect(calls.some(({ cmd }) => cmd === "update_check")).toBe(true);
  });

  it("can check again after finding Grab-it up to date", async () => {
    backend({ update: { state: "upToDate", current: "0.2.1", checkedAt: 1 } });
    render(<AppWindow />);
    expect(await screen.findByText("v0.2.1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Check for updates" })).toBeEnabled();
  });

  it("disables the check while one runs", async () => {
    backend({ update: { state: "checking", current: "0.2.1" } });
    render(<AppWindow />);
    expect(await screen.findByRole("button", { name: "Checking for updates" })).toBeDisabled();
  });

  it("shows a waiting update in the sidebar and installs it from the dialog", async () => {
    const calls = backend({ update: { state: "available", info: UPDATE, declined: false } });
    render(<AppWindow />);
    expect(await screen.findByText("Update available")).toBeInTheDocument();
    expect(screen.getByText("Version 0.3.0")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "View" }));
    const dialog = screen.getByRole("dialog", { name: "Updates" });
    expect(within(dialog).getByText("Grab-it 0.3.0 is available")).toBeInTheDocument();
    expect(within(dialog).getByText("Settings opens as a dialog")).toBeInTheDocument();
    expect(within(dialog).getByRole("region", { name: "Changes in 0.2.2" })).toHaveTextContent("Keeps permissions");

    await userEvent.click(within(dialog).getByRole("button", { name: "Install and restart" }));
    expect(calls.some(({ cmd }) => cmd === "update_install")).toBe(true);
  });

  it("says Later without installing", async () => {
    const calls = backend({ update: { state: "available", info: UPDATE, declined: false } });
    render(<AppWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "View" }));
    await userEvent.click(screen.getByRole("button", { name: "Later" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(calls.some(({ cmd }) => cmd === "update_later")).toBe(true);
    expect(calls.some(({ cmd }) => cmd === "update_install")).toBe(false);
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

  it("is the app route", () => {
    backend();
    render(<App route="app" />);
    expect(screen.getByRole("button", { name: "New capture" })).toBeInTheDocument();
  });
});

describe("viewFromHash", () => {
  it.each([
    ["#/app", "library"],
    ["#/app/library", "library"],
    ["#/app/settings", "settings"],
    ["#/app/ai-settings", "ai-settings"],
    ["#/app/welcome", "welcome"],
    ["#/app/nowhere", "library"],
  ] as const)("maps %j to %s", (hash, view) => {
    expect(viewFromHash(hash)).toBe(view);
    expect(routeFromHash(hash)).toBe("app");
  });
});
