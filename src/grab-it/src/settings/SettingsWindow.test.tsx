import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { PointerEventsCheckLevel, type UserEvent } from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import SettingsWindow from "./SettingsWindow";
import { HUB_ACTIVITY_EVENT } from "../hub/api";
import { LIBRARY_CHANGED_EVENT } from "../library/api";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";
import { camera, fakeMedia, type FakeMedia } from "../webcam/testMedia";
import { mockCommands, type CommandCall } from "../test/mockCommands";
import { testSettings } from "../test/settingsFixture";
import type { Settings_Serialize } from "../app/bindings";
import {
  APPEARANCE_CHANGED_EVENT,
  SETTINGS_CHANGED_EVENT,
  DEFAULT_AI_PREFERENCES,
  DEFAULT_APPEARANCE,
  DEFAULT_RECORDING,
  DEFAULT_RETENTION,
  FFMPEG_STATUS_EVENT,
  keystrokesHint,
  listCameras,
  type AfterCapture,
  type AiPreferences,
  type Appearance,
  type FfmpegStatus,
  type Microphone,
  type RecordingSettings,
  type Retention,
  type SaveLayout,
  type SettingsSection,
  type UpdateChannel,
} from "./api";

const MB = 1024 * 1024;
const GB = 1024 * MB;

type KindName = "image" | "gif" | "video";

const DEFAULT_HOTKEYS = testSettings().hotkeys;

interface Backend {
  loadError?: string;
  autostart?: boolean;
  afterCapture: AfterCapture;
  copyToClipboard: boolean;
  regionToolbar: boolean;
  toolbarTick: boolean;
  copySound: boolean;
  copySoundVolume: number;
  recordingActive: boolean;
  previewError?: string;
  ai: AiPreferences;
  testResult: string;
  models?: string[] | string;
  claudePath: string | null;
  codexPath: string | null;
  autoBackdrop?: boolean;
  showPointer?: boolean;
  appearance?: Appearance;
  positionIgnored?: boolean;
  recording?: RecordingSettings;
  retention: Retention;
  usage: Record<KindName, { count: number; bytes: number }>;
  older: Record<KindName, { count: number; bytes: number }>;
  storageFails?: boolean;
  unproven?: number;
  ffmpeg: FfmpegStatus;
  ffmpegAfterRetry: FfmpegStatus;
  ffmpegRetryError?: string;
  rememberedCameras?: unknown;
  microphones: Microphone[];
  microphoneNote: string | null;
  systemSound: boolean;
  saveFolder: string;
  saveLayout: SaveLayout;
  hotkeys: typeof DEFAULT_HOTKEYS;
  hotkeyWarnings: string[];
  hotkeyProblems: string[];
  unlockedKey?: string;
  printScreenOn?: boolean;
  picked: string | null;
  setError?: string;
  hold?: Promise<void>;
  captureCount?: number | string;
  redescribeError?: string;
  showInDock?: boolean;
  agentAccess?: boolean;
  updateChannel?: UpdateChannel;
  skillInstalled?: string[];
  skillCurrent?: boolean;
  installError?: string;
  calls: CommandCall[];
}

function mockBackend(initial: Partial<Backend> = {}): Backend {
  const backend: Backend = {
    afterCapture: "quickAccess",
    copyToClipboard: true,
    regionToolbar: false,
    toolbarTick: false,
    copySound: false,
    copySoundVolume: 50,
    recordingActive: false,
    ai: { ...DEFAULT_AI_PREFERENCES },
    testResult: "qwen3-vl:4b (4.4B, Q4_K_M)",
    claudePath: "/usr/local/bin/claude",
    codexPath: "/opt/homebrew/bin/codex",
    saveFolder: "/home/me/Pictures/Grab-it",
    saveLayout: { byMonth: false, includeAppName: false },
    picked: "/data/Shots",
    hotkeys: { ...DEFAULT_HOTKEYS },
    hotkeyWarnings: [],
    hotkeyProblems: [],
    ffmpeg: { state: "ready", path: "/usr/bin/ffmpeg", encoder: "libopenh264" },
    ffmpegAfterRetry: { state: "downloading", downloaded: 0, total: 0 },
    microphones: [],
    microphoneNote: null,
    systemSound: true,
    retention: { ...DEFAULT_RETENTION },
    usage: {
      image: { count: 1102, bytes: 412 * MB },
      gif: { count: 96, bytes: 1.1 * GB },
      video: { count: 86, bytes: 4.7 * GB },
    },
    older: {
      image: { count: 0, bytes: 0 },
      gif: { count: 12, bytes: 255 * MB },
      video: { count: 72, bytes: 3.7 * GB },
    },
    calls: [],
    ...initial,
  };
  const settings = (): Settings_Serialize =>
    testSettings({
      saveFolder: backend.saveFolder,
      saveLayout: backend.saveLayout,
      hotkeys: backend.hotkeys,
      afterCapture: backend.afterCapture,
      copyToClipboard: backend.copyToClipboard,
      regionToolbar: backend.regionToolbar,
      toolbarTick: backend.toolbarTick,
      copySound: backend.copySound,
      copySoundVolume: backend.copySoundVolume,
      ai: backend.ai,
      editor: {
        ...(backend.autoBackdrop === undefined ? {} : { autoBackdrop: backend.autoBackdrop }),
        ...(backend.showPointer === undefined ? {} : { showPointer: backend.showPointer }),
      },
      showInDock: backend.showInDock ?? false,
      appearance: backend.appearance ?? DEFAULT_APPEARANCE,
      recording: backend.recording ?? DEFAULT_RECORDING,
      retention: backend.retention,
      agentAccess: backend.agentAccess ?? false,
      updateChannel: backend.updateChannel ?? "stable",
    });
  const guard = () => {
    if (backend.setError) throw backend.setError;
  };
  const printScreenConflict = () =>
    (backend.printScreenOn ?? false) && Object.values(backend.hotkeys).includes("PrintScreen");
  backend.calls = mockCommands(
    {
      get_settings: () => {
        if (backend.loadError) throw backend.loadError;
        return settings();
      },
      set_show_in_dock: ({ enabled }) => {
        guard();
        backend.showInDock = enabled;
        return settings();
      },
      window_position_ignored: () => backend.positionIgnored ?? false,
      set_appearance: async ({ appearance }) => {
        await backend.hold;
        guard();
        backend.appearance = { ...DEFAULT_APPEARANCE, ...appearance };
        return settings();
      },
      set_recording: ({ recording }) => {
        guard();
        const webcamShape = recording.webcamShape === "rounded" ? "round" : recording.webcamShape;
        backend.recording = { ...DEFAULT_RECORDING, ...recording, webcamShape: webcamShape ?? DEFAULT_RECORDING.webcamShape };
        return settings();
      },
      set_retention: ({ retention }) => {
        guard();
        backend.retention = { ...DEFAULT_RETENTION, ...retention };
        return settings();
      },
      library_storage: ({ candidate }) => {
        if (backend.storageFails) throw new Error("unexpected command library_storage");
        const retention = candidate ?? backend.retention;
        const due = (kind: KindName) =>
          retention[kind] === null
            ? { count: 0, bytes: 0 }
            : retention[kind] === 0
              ? backend.usage[kind]
              : backend.older[kind];
        return {
          ...backend.usage,
          disk: { free: 100 * GB, total: 500 * GB },
          due: { image: due("image"), gif: due("gif"), video: due("video") },
          unproven: backend.unproven ?? 0,
          failed: 0,
        };
      },
      library_clean_up: ({ retention }) => {
        const removed = (kind: KindName) => (retention?.[kind] === 0 ? backend.usage[kind] : { count: 0, bytes: 0 });
        const kinds: KindName[] = ["image", "gif", "video"];
        return {
          count: kinds.reduce((sum, kind) => sum + removed(kind).count, 0),
          bytes: kinds.reduce((sum, kind) => sum + removed(kind).bytes, 0),
          failed: 0,
        };
      },
      ffmpeg_status: () => backend.ffmpeg,
      ffmpeg_retry: () => {
        if (backend.ffmpegRetryError) throw backend.ffmpegRetryError;
        backend.ffmpeg = backend.ffmpegAfterRetry;
        return backend.ffmpeg;
      },
      recording_microphones: () => ({ microphones: backend.microphones, note: backend.microphoneNote }),
      remember_cameras: ({ cameras }) => {
        backend.rememberedCameras = cameras;
        return null;
      },
      recording_system_audio: () => backend.systemSound,
      get_autostart: () => {
        if (backend.autostart === undefined) throw "not supported";
        return backend.autostart;
      },
      set_autostart: ({ enabled }) => {
        guard();
        backend.autostart = enabled;
        return backend.autostart;
      },
      hub_activity: () => ({ recording: backend.recordingActive, steps: false }),
      set_copy_sound: ({ enabled }) => {
        guard();
        backend.copySound = enabled;
        return settings();
      },
      set_copy_sound_volume: ({ volume }) => {
        guard();
        backend.copySoundVolume = Math.min(100, volume);
        return settings();
      },
      preview_copy_sound: () => {
        if (backend.previewError) throw backend.previewError;
        return null;
      },
      set_preferences: ({ preferences }) => {
        guard();
        backend.afterCapture = preferences.afterCapture;
        backend.copyToClipboard = preferences.copyToClipboard;
        backend.regionToolbar = preferences.regionToolbar ?? backend.regionToolbar;
        backend.toolbarTick = preferences.toolbarTick ?? backend.toolbarTick;
        const { automaticDescriptions, ...ai } = preferences.ai ?? {};
        backend.ai = { ...backend.ai, ...ai, ...(automaticDescriptions == null ? {} : { automaticDescriptions }) };
        return settings();
      },
      ai_test_connection: () => {
        if (backend.testResult.startsWith("error:")) throw backend.testResult.slice(6).trim();
        return backend.testResult;
      },
      ai_list_models: () => {
        if (typeof backend.models === "string") throw backend.models;
        return backend.models ?? [];
      },
      ai_redescribe_all: () => {
        if (backend.redescribeError) throw backend.redescribeError;
        return null;
      },
      ai_capture_count: () => {
        if (typeof backend.captureCount === "string") throw backend.captureCount;
        return backend.captureCount ?? 12;
      },
      ai_clis: () => ({ claudeCode: backend.claudePath, codex: backend.codexPath }),
      set_auto_backdrop: ({ enabled }) => {
        guard();
        backend.autoBackdrop = enabled;
        return settings();
      },
      set_show_pointer: ({ enabled }) => {
        guard();
        backend.showPointer = enabled;
        return settings();
      },
      set_save_folder: ({ path }) => {
        guard();
        backend.saveFolder = path;
        return settings();
      },
      set_save_layout: ({ layout }) => {
        guard();
        backend.saveLayout = { byMonth: false, includeAppName: false, ...layout };
        return settings();
      },
      set_hotkeys: ({ hotkeys }) => {
        guard();
        backend.hotkeys = { ...DEFAULT_HOTKEYS, ...hotkeys, steps: hotkeys.steps ?? DEFAULT_HOTKEYS.steps, scroll: hotkeys.scroll ?? "" };
        return { settings: settings(), warnings: backend.hotkeyWarnings };
      },
      hotkey_problems: () => backend.hotkeyProblems,
      reload_api_key: () => {
        if (backend.unlockedKey !== undefined) {
          backend.ai = { ...backend.ai, apiKey: backend.unlockedKey, apiKeyStorage: "keychain" };
        }
        return settings();
      },
      pause_hotkeys: () => undefined,
      resume_hotkeys: () => undefined,
      printscreen_conflict: () => printScreenConflict(),
      set_agent_access: ({ enabled }) => {
        guard();
        backend.agentAccess = enabled;
        return settings();
      },
      set_update_channel: ({ channel }) => {
        guard();
        backend.updateChannel = channel;
        return settings();
      },
      agent_skill_status: () => ({ installed: backend.skillInstalled ?? [], current: backend.skillCurrent ?? true }),
      install_agent_skill: () => {
        if (backend.installError) throw backend.installError;
        backend.skillInstalled = ["/home/me/.agents/skills/grab-it/SKILL.md", "/home/me/.claude/skills/grab-it/SKILL.md"];
        return { installed: backend.skillInstalled, current: true };
      },
    },
    {
      shouldMockEvents: true,
      otherwise: (cmd) => {
        if (cmd === "plugin:dialog|open") return backend.picked;
        throw new Error(`unexpected command ${cmd}`);
      },
    },
  );
  return backend;
}

const commands = (backend: Backend) => backend.calls.map((call) => call.cmd);
const payloadsOf = (backend: Backend, cmd: string) =>
  backend.calls.filter((call) => call.cmd === cmd).map((call) => call.payload);

let user: UserEvent;

beforeEach(() => {
  user = userEvent.setup({ delay: null, pointerEventsCheck: PointerEventsCheckLevel.Never });
});

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

async function openPage(section: SettingsSection, initial: Partial<Backend> = {}) {
  const backend = mockBackend(initial);
  render(<SettingsWindow section={section} />);
  await settle();
  return backend;
}

const fill = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });

const optionsOf = (menu: HTMLElement) => within(menu).getAllByRole("option").map((option) => option.textContent);

describe("SettingsWindow", () => {
  it("shows every page when none is given", async () => {
    mockBackend({ autostart: false });
    render(<SettingsWindow />);
    await settle();
    expect(screen.getByRole("heading", { level: 1, name: "Settings" })).toBeInTheDocument();
    expect(screen.getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent)).toEqual([
      "Grab-it on this computer",
      "When a capture is done",
      "Toolbar",
      "New captures",
      "Save recordings as",
      "Text size",
      "Popup after a capture",
      "Save folder",
      "Updates",
      "Keep",
      "Cleanup",
      "Describing captures",
      "Described by",
      "Your library",
      "Command line",
      "Capture hotkeys",
    ]);
  });

  it("says why the settings could not be read, with nothing to change", async () => {
    await openPage("general", { loadError: "settings.json is not readable" });
    expect(screen.getByRole("status")).toHaveTextContent("settings.json is not readable");
    expect(screen.getByRole("button", { name: "Change…" })).toBeDisabled();
    expect(screen.getByRole("switch", { name: "Organise by month" })).toBeDisabled();
  });

  it("saves month folders and app names independently, keeping what was saved when that fails", async () => {
    const backend = await openPage("general");
    const months = screen.getByRole("switch", { name: "Organise by month" });
    const apps = screen.getByRole("switch", { name: "Include app names in filenames" });
    expect(months).toHaveAccessibleDescription(/originals\/2026-11 and recordings\/2026-11/);
    expect(apps).toHaveAccessibleDescription(/2026-11-24 14-32-08 – Firefox.png/);
    expect(months).not.toBeChecked();
    expect(apps).not.toBeChecked();

    backend.setError = "Could not save the layout";
    await user.click(apps);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Could not save the layout"));
    expect(apps).not.toBeChecked();

    backend.setError = undefined;
    await user.click(apps);
    await waitFor(() => expect(apps).toBeChecked());
    expect(months).not.toBeChecked();
    await user.click(months);
    await waitFor(() => expect(months).toBeChecked());
    expect(apps).toBeChecked();
    expect(payloadsOf(backend, "set_save_layout").slice(1)).toEqual([
      { layout: { byMonth: false, includeAppName: true } },
      { layout: { byMonth: true, includeAppName: true } },
    ]);
  });

  it("changes the save folder to the picked folder", async () => {
    const backend = await openPage("general");
    const folder = screen.getByLabelText("Save folder");
    expect(folder).toHaveValue("/home/me/Pictures/Grab-it");

    await user.click(screen.getByRole("button", { name: "Change…" }));

    await waitFor(() => expect(folder).toHaveValue("/data/Shots"));
    expect(screen.getByRole("status")).toHaveTextContent("Save folder updated.");
    expect(payloadsOf(backend, "plugin:dialog|open")).toMatchObject([
      { options: { directory: true, defaultPath: "/home/me/Pictures/Grab-it" } },
    ]);
    expect(payloadsOf(backend, "set_save_folder")).toEqual([{ path: "/data/Shots" }]);
  });

  it("keeps the folder when the dialog is cancelled", async () => {
    const backend = await openPage("general", { picked: null });
    await user.click(screen.getByRole("button", { name: "Change…" }));
    await waitFor(() => expect(commands(backend)).toContain("plugin:dialog|open"));
    await settle();

    expect(screen.getByLabelText("Save folder")).toHaveValue("/home/me/Pictures/Grab-it");
    expect(commands(backend)).not.toContain("set_save_folder");
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  it("shows the error when the folder cannot be used", async () => {
    await openPage("general", { setError: "Permission denied (os error 13)" });
    await user.click(screen.getByRole("button", { name: "Change…" }));

    expect(await screen.findByText("Permission denied (os error 13)")).toBe(screen.getByRole("status"));
    expect(screen.getByLabelText("Save folder")).toHaveValue("/home/me/Pictures/Grab-it");
  });

  describe("on a Mac", () => {
    beforeEach(() => {
      vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
    });

    it.each<[title: RegExp, section: SettingsSection, command: string]>([
      [/Show Grab-it in the Dock/, "general", "set_show_in_dock"],
      [/Start Grab-it when you sign in/, "general", "set_autostart"],
      [/Play a sound when copying/, "capture", "set_copy_sound"],
      [/Frame new captures with the last backdrop/, "editor", "set_auto_backdrop"],
      [/Show the pointer in new captures/, "editor", "set_show_pointer"],
      [/Let AI agents use Grab-it/, "agents", "set_agent_access"],
    ])("saves %s at once, off until then and when saving fails", async (name, section, command) => {
      const backend = await openPage(section, { autostart: false, setError: "disk full" });
      const toggle = screen.getByRole("switch", { name });
      expect(toggle).toBeEnabled();
      expect(toggle).not.toBeChecked();

      await user.click(toggle);
      await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("disk full"));
      expect(toggle).not.toBeChecked();

      backend.setError = undefined;
      await user.click(toggle);
      await waitFor(() => expect(toggle).toBeChecked());
      expect(screen.getByRole("status")).toHaveTextContent("Saved.");
      await user.click(toggle);
      await waitFor(() => expect(toggle).not.toBeChecked());
      expect(payloadsOf(backend, command)).toEqual([{ enabled: true }, { enabled: true }, { enabled: false }]);
    });
  });

  it("leaves out the Dock off a Mac, and starting at sign-in where the system cannot say", async () => {
    mockBackend({ autostart: false });
    const { unmount } = render(<SettingsWindow section="general" />);
    await settle();
    expect(screen.getByRole("switch", { name: /Start Grab-it/ })).toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: /in the Dock/ })).not.toBeInTheDocument();
    unmount();

    await openPage("general");
    expect(screen.getByLabelText("Save folder")).toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: /Start Grab-it/ })).not.toBeInTheDocument();
  });

  it("saves each capture preference at once with the others, keeping what was saved when that fails", async () => {
    const backend = await openPage("capture", { setError: "disk full" });
    const quick = screen.getByRole("radio", { name: /Show Quick Access/ });
    const editor = screen.getByRole("radio", { name: /Open the editor/ });
    const copy = screen.getByRole("switch", { name: /Copy every capture/ });
    const region = screen.getByRole("switch", { name: /Show the toolbar for region captures/ });
    const tick = screen.getByRole("switch", { name: /Show a tick in the toolbar after a capture/ });
    expect(quick).toBeChecked();
    expect(copy).toBeChecked();
    expect(region).not.toBeChecked();
    expect(tick).not.toBeChecked();

    await user.click(editor);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("disk full"));
    expect(quick).toBeChecked();

    backend.setError = undefined;
    const last = () => payloadsOf(backend, "set_preferences").pop();
    const preferences = {
      afterCapture: "editor",
      copyToClipboard: true,
      regionToolbar: false,
      toolbarTick: false,
    };
    await user.click(editor);
    await waitFor(() => expect(editor).toBeChecked());
    expect(screen.getByRole("status")).toHaveTextContent("Saved.");
    expect(last()).toEqual({ preferences });
    await user.click(copy);
    await waitFor(() => expect(copy).not.toBeChecked());
    expect(last()).toEqual({ preferences: { ...preferences, copyToClipboard: false } });
    await user.click(region);
    await waitFor(() => expect(region).toBeChecked());
    expect(tick).not.toBeChecked();
    expect(last()).toEqual({ preferences: { ...preferences, copyToClipboard: false, regionToolbar: true } });
    await user.click(tick);
    await waitFor(() => expect(tick).toBeChecked());
    expect(last()).toEqual({ preferences: { ...preferences, copyToClipboard: false, regionToolbar: true, toolbarTick: true } });
  });

  it("previews the copy sound even while it is off, saying why when it cannot", async () => {
    const backend = await openPage("capture");
    const toggle = screen.getByRole("switch", { name: "Play a sound when copying" });
    const preview = screen.getByRole("button", { name: "Preview sound" });
    expect(preview).toHaveAttribute("title", "Preview sound");
    expect(preview.querySelector("svg")).not.toBeNull();
    expect(preview.textContent).toBe("");
    expect(preview.parentElement).toBe(toggle.parentElement);

    await user.click(preview);
    expect(payloadsOf(backend, "preview_copy_sound")).toHaveLength(1);
    await waitFor(() => expect(preview).toBeEnabled());
    backend.previewError = "No default audio output is available.";
    await user.click(preview);
    expect(await screen.findByText("No default audio output is available.")).toBeInTheDocument();
    expect(toggle).not.toBeChecked();
    expect(commands(backend)).not.toContain("set_copy_sound");
  });

  it("saves the volume on release, enabled while the sound is off, without playing it", async () => {
    const backend = await openPage("capture");
    const volume = screen.getByRole("slider", { name: "Volume" });
    const shown = () => document.querySelector(".scale-value[data-for='copy-sound-volume']")?.textContent;
    expect(volume).toBeEnabled();
    expect(volume).toHaveValue("50");
    expect(shown()).toBe("50%");

    fireEvent.change(volume, { target: { value: "20" } });
    fireEvent.change(volume, { target: { value: "35" } });
    expect(shown()).toBe("35%");
    expect(volume).toBeEnabled();
    expect(commands(backend)).not.toContain("set_copy_sound_volume");
    fireEvent.pointerUp(volume);
    await settle();
    expect(backend.copySoundVolume).toBe(35);

    fireEvent.change(volume, { target: { value: "0" } });
    fireEvent.keyUp(volume, { key: "Home" });
    await settle();
    expect(volume).toHaveValue("0");
    fireEvent.pointerUp(volume);
    expect(payloadsOf(backend, "set_copy_sound_volume")).toEqual([{ volume: 35 }, { volume: 0 }]);
    expect(commands(backend)).not.toContain("preview_copy_sound");
  });

  it("reports a volume that cannot be saved and keeps the saved value", async () => {
    await openPage("capture", { copySoundVolume: 60, setError: "disk full" });
    const volume = screen.getByRole("slider", { name: "Volume" });
    fireEvent.change(volume, { target: { value: "10" } });
    fireEvent.pointerUp(volume);
    expect(await screen.findByText("disk full")).toBeInTheDocument();
    expect(volume).toBeEnabled();
    await waitFor(() => expect(volume).toHaveValue("60"));
    expect(screen.getByText("60%")).toBeInTheDocument();
  });

  it("disables preview while a recording is under way and re-enables it afterwards", async () => {
    await openPage("capture", { recordingActive: true });
    const preview = screen.getByRole("button", { name: "Preview sound" });
    expect(preview).toBeDisabled();
    expect(preview).toHaveAccessibleDescription("Preview is unavailable while recording.");

    await emit(HUB_ACTIVITY_EVENT, { recording: false, steps: false });
    await waitFor(() => expect(preview).toBeEnabled());
    expect(screen.queryByText("Preview is unavailable while recording.")).not.toBeInTheDocument();
    await emit(HUB_ACTIVITY_EVENT, { recording: true, steps: false });
    await waitFor(() => expect(preview).toBeDisabled());
  });
});

describe("SettingsWindow hotkeys", () => {
  const field = (label: string) => screen.getByLabelText(label);

  it("shows the current hotkeys", async () => {
    await openPage("hotkeys");
    expect(field("Region")).toHaveValue("PrintScreen");
    expect(field("Window")).toHaveValue("Alt+PrintScreen");
    expect(field("Screen")).toHaveValue("Ctrl+PrintScreen");
    expect(field("Open library")).toHaveValue("Alt+Shift+PrintScreen");
    expect(field("Capture & record…")).toHaveValue("Ctrl+Alt+PrintScreen");
    expect(field("Step capture")).toHaveValue("Ctrl+Alt+Shift+PrintScreen");
    expect(field("Scrolling capture")).toHaveValue("");
    expect(field("Scrolling capture")).toHaveAttribute("placeholder", "None");
    expect(screen.getByRole("button", { name: "Save hotkeys" })).toBeDisabled();
  });

  it("records a new hotkey and saves it", async () => {
    const backend = await openPage("hotkeys");
    await user.click(field("Region"));
    await user.keyboard("{Control>}{Shift>}[KeyR]{/Shift}{/Control}");
    expect(field("Region")).toHaveValue("Ctrl+Shift+R");
    await user.click(screen.getByRole("button", { name: "Save hotkeys" }));

    expect(await screen.findByText("Hotkeys updated.")).toBe(screen.getByRole("status"));
    expect(screen.getByRole("status")).toHaveClass("status-hotkeys-saved");
    expect(payloadsOf(backend, "set_hotkeys")).toEqual([{ hotkeys: { ...DEFAULT_HOTKEYS, region: "Ctrl+Shift+R" } }]);
    expect(screen.getByRole("button", { name: "Save hotkeys" })).toBeDisabled();
  });

  it("reverts unsaved hotkey changes", async () => {
    const backend = await openPage("hotkeys");
    await user.click(field("Screen"));
    await user.keyboard("[F9]");
    expect(field("Screen")).toHaveValue("F9");
    await user.click(screen.getByRole("button", { name: "Revert" }));

    expect(field("Screen")).toHaveValue("Ctrl+PrintScreen");
    expect(commands(backend)).not.toContain("set_hotkeys");
  });

  it("shows hotkeys the system would not register", async () => {
    const taken = "Region hotkey F9 is already used by another app.";
    const advice = "Close that app and press Save hotkeys to try again, or pick other keys.";
    await openPage("hotkeys", { hotkeyWarnings: [taken, advice] });
    await user.click(field("Region"));
    await user.keyboard("[F9]");
    await user.click(screen.getByRole("button", { name: "Save hotkeys" }));
    const shown = await screen.findByText(`${taken} ${advice}`);
    expect(shown).toHaveClass("status-warning");
    expect(shown).not.toHaveClass("status-hotkeys-saved");
  });

  it("shows why hotkeys were rejected and keeps the draft", async () => {
    await openPage("hotkeys", { setError: "Window and Region use the same hotkey." });
    await user.click(field("Window"));
    await user.keyboard("[PrintScreen]");
    await user.click(screen.getByRole("button", { name: "Save hotkeys" }));

    expect(await screen.findByText("Window and Region use the same hotkey.")).toBeInTheDocument();
    expect(field("Window")).toHaveValue("PrintScreen");
  });

  it("clears the Scrolling capture hotkey with Backspace or the Clear button", async () => {
    const backend = await openPage("hotkeys", { hotkeys: { ...DEFAULT_HOTKEYS, scroll: "Ctrl+Alt+S" } });
    await user.click(field("Scrolling capture"));
    await user.keyboard("[Backspace]");
    expect(field("Scrolling capture")).toHaveValue("");
    expect(screen.queryByRole("button", { name: "Clear the Scrolling capture hotkey" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Revert" }));
    await user.click(screen.getByRole("button", { name: "Clear the Scrolling capture hotkey" }));
    await user.click(screen.getByRole("button", { name: "Save hotkeys" }));
    await waitFor(() => expect(backend.hotkeys.scroll).toBe(""));
  });

  it("offers a Record hotkey that is empty until one is chosen", async () => {
    const backend = await openPage("hotkeys");
    expect(field("Record")).toHaveValue("");
    await user.click(field("Record"));
    await user.keyboard("{Control>}{Alt>}[KeyR]{/Alt}{/Control}");
    await user.click(screen.getByRole("button", { name: "Save hotkeys" }));
    await waitFor(() => expect(backend.hotkeys.record).toBe("Ctrl+Alt+R"));
    expect(screen.getByRole("button", { name: "Clear the Record hotkey" })).toBeInTheDocument();
  });

  it("records Super, which WebKitGTK sends only as a key of its own", async () => {
    await openPage("hotkeys");
    const region = field("Region");
    await user.click(region);
    fireEvent.keyDown(region, { key: "Control", code: "ControlLeft", ctrlKey: true });
    fireEvent.keyDown(region, { key: "Super", code: "OSLeft", ctrlKey: true });
    expect(region).toHaveValue("PrintScreen");
    fireEvent.keyDown(region, { key: "m", code: "KeyM", ctrlKey: true });
    expect(region).toHaveValue("Ctrl+Super+M");
    fireEvent.keyUp(region, { key: "Super", code: "OSLeft", ctrlKey: true });
    fireEvent.keyDown(region, { key: "k", code: "KeyK", ctrlKey: true });
    expect(region).toHaveValue("Ctrl+K");

    fireEvent.keyDown(region, { key: "Super", code: "OSLeft" });
    await user.click(field("Window"));
    await user.click(region);
    fireEvent.keyDown(region, { key: "m", code: "KeyM", ctrlKey: true });
    expect(region).toHaveValue("Ctrl+M");
  });

  it("says so when it cannot name the key", async () => {
    await openPage("hotkeys");
    const region = field("Region");
    await user.click(region);
    fireEvent.keyDown(region, { key: "Super", code: "MetaLeft" });
    fireEvent.keyUp(region, { key: "Super", code: "MetaLeft" });
    expect(screen.getByRole("alert")).toBeEmptyDOMElement();
    fireEvent.keyDown(region, { key: "ö", code: "Semicolon", ctrlKey: true });
    expect(region).toHaveValue("PrintScreen");
    expect(screen.getByRole("alert")).toHaveTextContent("Grab-it can't use that key. Press another one.");
    fireEvent.keyDown(region, { key: "Control", code: "ControlLeft", ctrlKey: true });
    fireEvent.keyDown(region, { key: "a", code: "KeyQ", ctrlKey: true });
    expect(region).toHaveValue("Ctrl+A");
    expect(screen.getByRole("alert")).toBeEmptyDOMElement();
  });

  it("refuses keys people type with, and says why until good ones are pressed", async () => {
    await openPage("hotkeys");
    await user.click(field("Region"));
    for (const key of ["[KeyS]", "{Shift>}[KeyS]{/Shift}", "[Enter]", "[Space]", "[Backspace]"]) {
      await user.keyboard(key);
      expect(field("Region")).toHaveValue("PrintScreen");
      expect(screen.getByRole("alert")).toHaveTextContent("would stop working in every other app. Add Ctrl, Alt or Super");
    }
    await user.keyboard("{Control>}[KeyS]{/Control}");
    expect(field("Region")).toHaveValue("Ctrl+S");
    expect(screen.getByRole("alert")).toBeEmptyDOMElement();
  });

  it("shows a hotkey that failed at start, and Save hotkeys tries it again", async () => {
    const taken = "Region hotkey `PrintScreen` could not be registered: taken";
    const backend = await openPage("hotkeys", { hotkeyProblems: [taken] });
    const problems = await screen.findByRole("status", { name: "Hotkeys that are not working" });
    expect(problems).toHaveTextContent(taken);
    const save = screen.getByRole("button", { name: "Save hotkeys" });
    expect(save).toBeEnabled();
    backend.hotkeyProblems = [];
    await user.click(save);
    await waitFor(() => expect(problems).not.toBeInTheDocument());
    expect(payloadsOf(backend, "set_hotkeys")).toEqual([{ hotkeys: DEFAULT_HOTKEYS }]);
    expect(save).toBeDisabled();
  });

  it("records PrintScreen from key up, as Windows sends no key down for it", async () => {
    await openPage("hotkeys", { hotkeys: { ...DEFAULT_HOTKEYS, region: "F9" } });
    fireEvent.keyUp(field("Region"), { key: "PrintScreen", code: "PrintScreen" });
    expect(field("Region")).toHaveValue("PrintScreen");
    fireEvent.keyUp(field("Region"), { key: "PrintScreen", code: "PrintScreen", altKey: true });
    expect(field("Region")).toHaveValue("Alt+PrintScreen");
  });

  it("keeps the key down PrintScreen combination when the modifier is released first", async () => {
    await openPage("hotkeys", { hotkeys: { ...DEFAULT_HOTKEYS, window: "F9" } });
    fireEvent.keyDown(field("Window"), { key: "PrintScreen", code: "PrintScreen", altKey: true });
    expect(field("Window")).toHaveValue("Alt+PrintScreen");
    fireEvent.keyUp(field("Window"), { key: "PrintScreen", code: "PrintScreen" });
    expect(field("Window")).toHaveValue("Alt+PrintScreen");

    fireEvent.keyUp(field("Window"), { key: "PrintScreen", code: "PrintScreen", ctrlKey: true });
    expect(field("Window")).toHaveValue("Ctrl+PrintScreen");
  });

  it("leaves Tab and Option+Tab to move the focus", async () => {
    await openPage("hotkeys");
    const moves = [{}, { shiftKey: true }, { altKey: true }, { altKey: true, shiftKey: true }].map((held) =>
      fireEvent.keyDown(field("Region"), { key: "Tab", code: "Tab", ...held }),
    );
    expect(moves).toEqual([true, true, true, true]);
    expect(field("Region")).toHaveValue(DEFAULT_HOTKEYS.region);
  });

  it("checks the PrintScreen conflict again after Save hotkeys", async () => {
    const backend = await openPage("hotkeys", { printScreenOn: true });
    const name = "PrintScreen also opens Windows' screen capture";
    const notice = screen.getByRole("region", { name });
    expect(notice).toHaveTextContent("choose another hotkey instead of PrintScreen below.");
    expect(within(notice).queryByRole("button", { name: "Dismiss PrintScreen notice" })).not.toBeInTheDocument();

    await user.click(field("Region"));
    await user.keyboard("{Control>}{Shift>}[KeyR]{/Shift}{/Control}");
    await user.click(screen.getByRole("button", { name: "Save hotkeys" }));

    await waitFor(() => expect(notice).not.toBeInTheDocument());
    expect(payloadsOf(backend, "printscreen_conflict")).toHaveLength(2);
  });

  it("drops the PrintScreen notice when you come back from Windows Settings", async () => {
    const backend = await openPage("hotkeys", { printScreenOn: true });
    const notice = await screen.findByRole("region", { name: "PrintScreen also opens Windows' screen capture" });
    backend.printScreenOn = false;
    fireEvent.focus(window);
    await waitFor(() => expect(notice).not.toBeInTheDocument());
  });

  it("pauses the global hotkeys while a hotkey field has focus", async () => {
    const backend = await openPage("hotkeys");
    const pauses = () => commands(backend).filter((cmd) => cmd === "pause_hotkeys" || cmd === "resume_hotkeys");
    await user.click(field("Region"));
    expect(pauses()).toEqual(["pause_hotkeys"]);

    await user.tab();
    expect(field("Window")).toHaveFocus();
    expect(pauses()).toEqual(["pause_hotkeys"]);

    await user.keyboard("{Control>}[PrintScreen]{/Control}");
    expect(field("Window")).toHaveValue("Ctrl+PrintScreen");

    await user.click(screen.getByRole("button", { name: "Revert" }));
    await waitFor(() => expect(pauses()).toEqual(["pause_hotkeys", "resume_hotkeys"]));
  });

  it("resumes the global hotkeys when Settings closes mid-recording", async () => {
    const backend = mockBackend();
    const { unmount } = render(<SettingsWindow section="hotkeys" />);
    await user.click(await screen.findByLabelText("Screen"));
    unmount();
    await waitFor(() => expect(commands(backend)).toContain("resume_hotkeys"));
  });
});

describe("SettingsWindow AI descriptions", () => {
  const ENDPOINT: AiPreferences = { ...DEFAULT_AI_PREFERENCES, enabled: true, provider: "endpoint" };
  const CLAUDE: AiPreferences = { ...DEFAULT_AI_PREFERENCES, enabled: true, provider: "claudeCode" };

  const use = () => screen.getByRole("switch", { name: /Use an AI provider/ });
  const describing = () => screen.getByRole("switch", { name: /Describe captures with AI/ });
  const newOnly = () => screen.getByRole("switch", { name: /Only describe new captures/ });
  const tidy = () => screen.getByRole("switch", { name: /Tidy up captured text/ });
  const provider = (name: RegExp) => screen.getByRole("radio", { name });
  const save = () => screen.getByRole("button", { name: "Save" });

  it("shows the saved AI settings with the privacy note", async () => {
    await openPage("ai", { ai: { ...DEFAULT_AI_PREFERENCES, apiKey: "sk-secret" } });
    expect(describing()).not.toBeChecked();
    expect(provider(/OpenAI-compatible endpoint/)).toBeChecked();
    expect(screen.getByLabelText("Endpoint URL")).toHaveValue("http://localhost:11434/v1");
    expect(screen.getByLabelText("Model")).toHaveValue("qwen3-vl:4b");
    expect(screen.getByLabelText("Preset")).toHaveValue("ollama");
    const key = screen.getByLabelText("API key");
    expect(key).toHaveAttribute("type", "password");
    expect(key).toHaveValue("sk-secret");
    expect(newOnly()).toBeChecked();
    expect(tidy()).toBeChecked();
    expect(tidy()).toBeDisabled();
    expect(screen.getByText(/nothing leaves this computer; a cloud endpoint receives your screenshots/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Analyse all again…" })).toBeDisabled();
  });

  it("keeps the switches as a draft until Save, starting a new user's descriptions and tidying off", async () => {
    const backend = await openPage("ai", { afterCapture: "editor" });
    expect(describing()).toBeDisabled();
    expect(newOnly()).toBeDisabled();
    expect(tidy()).toBeDisabled();

    await user.click(use());
    expect(use()).toBeChecked();
    expect(describing()).toBeEnabled();
    expect(describing()).not.toBeChecked();
    expect(tidy()).toBeEnabled();
    expect(tidy()).not.toBeChecked();
    expect(newOnly()).toBeDisabled();
    await user.click(describing());
    expect(newOnly()).toBeEnabled();
    expect(commands(backend)).not.toContain("set_preferences");

    await user.click(save());
    await waitFor(() =>
      expect(payloadsOf(backend, "set_preferences")).toEqual([
        {
          preferences: {
            afterCapture: "editor",
            copyToClipboard: true,
            regionToolbar: false,
            toolbarTick: false,
            ai: { ...ENDPOINT, automaticDescriptions: true, tidyText: false },
          },
        },
      ]),
    );
    expect(await screen.findByText("Saved.")).toBe(screen.getByRole("status"));
    await waitFor(() => expect(save()).toBeDisabled());
  });

  it("asks with the count before a save describes the whole library", async () => {
    const backend = await openPage("ai", { captureCount: 42 });
    await user.click(use());
    await user.click(describing());
    await user.click(newOnly());
    await user.click(save());

    const question = await screen.findByText("Describe 42 screenshots?");
    expect(payloadsOf(backend, "ai_capture_count")).toEqual([{ waiting: true }]);
    expect(screen.getByText("Earlier captures not yet described are sent to the provider.")).toBeInTheDocument();
    expect(screen.queryByText(/replaces the current descriptions/)).not.toBeInTheDocument();
    await user.click(within(question.closest<HTMLElement>(".row")!).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByText("Describe 42 screenshots?")).not.toBeInTheDocument();
    expect(commands(backend)).not.toContain("set_preferences");
    expect(use()).toBeChecked();

    await user.click(save());
    await user.click(await screen.findByRole("button", { name: "Confirm and save" }));
    await waitFor(() => expect(backend.ai).toMatchObject({ enabled: true, automaticDescriptions: true, newCapturesOnly: false }));
  });

  it("saves nothing when it cannot count what a save would describe", async () => {
    const backend = await openPage("ai", { ai: CLAUDE, captureCount: "library database error: disk I/O error" });
    await user.click(newOnly());
    await user.click(save());
    expect(await screen.findByText("library database error: disk I/O error")).toHaveClass("ai-result-error");
    expect(commands(backend)).not.toContain("set_preferences");
    expect(newOnly()).not.toBeChecked();
    expect(save()).toBeEnabled();
  });

  it("puts back the saved settings on Cancel, saving nothing", async () => {
    const backend = await openPage("ai", { ai: CLAUDE });
    await user.click(provider(/^Codex/));
    await user.click(use());
    expect(provider(/^Codex/)).toBeChecked();
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    expect(provider(/Claude Code/)).toBeChecked();
    expect(use()).toBeChecked();
    expect(screen.getByLabelText("Model")).toHaveValue("haiku");
    expect(screen.queryByRole("button", { name: "Cancel" })).not.toBeInTheDocument();
    expect(save()).toBeDisabled();
    expect(commands(backend)).not.toContain("set_preferences");
  });

  it("keeps the draft and the saved provider when the save fails", async () => {
    const backend = await openPage("ai", { ai: CLAUDE, setError: "settings.json is read-only" });
    await user.click(provider(/^Codex/));
    await user.click(save());

    expect(await screen.findByText(/settings.json is read-only/)).toBeInTheDocument();
    expect(backend.ai.provider).toBe("claudeCode");
    expect(provider(/^Codex/)).toBeChecked();
    backend.setError = undefined;
    await user.click(save());
    await waitFor(() => expect(backend.ai.provider).toBe("codex"));
  });

  it("stops describing with Save while keeping the provider on", async () => {
    const backend = await openPage("ai", { ai: CLAUDE });
    expect(describing()).toBeChecked();
    await user.click(describing());
    await user.click(save());

    await waitFor(() => expect(backend.ai.automaticDescriptions).toBe(false));
    expect(backend.ai.enabled).toBe(true);
    expect(commands(backend)).not.toContain("ai_capture_count");
    await waitFor(() => expect(screen.getByRole("button", { name: "Analyse all again…" })).toBeDisabled());
  });

  it("saves a cloud endpoint, model and key without the spaces around them", async () => {
    const backend = await openPage("ai", { ai: ENDPOINT });
    fill("Endpoint URL", " http://localhost:11434/v1/ ");
    expect(save()).toBeDisabled();

    fill("Endpoint URL", " https://api.openai.com/v1 ");
    fill("Model", "");
    expect(save()).toBeDisabled();
    expect(screen.getByRole("button", { name: "Test connection" })).toBeDisabled();
    fill("Model", "gpt-4o-mini ");
    fill("API key", "sk-123");
    await user.click(save());

    await waitFor(() =>
      expect(backend.ai).toEqual({ ...ENDPOINT, endpoint: "https://api.openai.com/v1", model: "gpt-4o-mini", apiKey: "sk-123" }),
    );
    await waitFor(() => expect(save()).toBeDisabled());
    expect(screen.getByLabelText("Endpoint URL")).toHaveValue("https://api.openai.com/v1");
  });

  it("fills in the endpoint and model from a preset, saving them with Save", async () => {
    const backend = await openPage("ai", { ai: ENDPOINT });
    const preset = screen.getByLabelText("Preset");
    expect(optionsOf(preset)).toEqual(["Custom", "LM Studio", "Ollama", "OpenRouter", "OpenAI", "Anthropic"]);

    await user.selectOptions(preset, "OpenRouter");

    expect(screen.getByLabelText("Endpoint URL")).toHaveValue("https://openrouter.ai/api/v1");
    expect(screen.getByLabelText("Model")).toHaveValue("openai/gpt-5-mini");
    expect(preset).toHaveValue("openrouter");
    expect(screen.getByTestId("ai-setup")).toHaveTextContent("Create an API key at openrouter.ai/keys");
    expect(screen.getByText(/a cloud endpoint receives your screenshots/)).toHaveClass("ai-privacy-cloud");
    expect(commands(backend)).not.toContain("set_preferences");

    fill("API key", "sk-or-1");
    await user.click(save());
    await waitFor(() =>
      expect(backend.ai).toEqual({
        ...ENDPOINT,
        endpoint: "https://openrouter.ai/api/v1",
        model: "openai/gpt-5-mini",
        apiKey: "sk-or-1",
      }),
    );
  });

  it("keeps the preset for a model ID of the user's own, and shows Custom for their own URL", async () => {
    await openPage("ai", { ai: ENDPOINT });
    const preset = screen.getByLabelText("Preset");
    expect(preset).toHaveValue("ollama");
    expect(screen.getByTestId("ai-setup")).toHaveTextContent('run "ollama pull qwen3-vl:4b"');
    fill("Model", "llava:13b");
    expect(preset).toHaveValue("ollama");

    fill("Endpoint URL", "http://gpu-box.lan:8080/v1");
    expect(preset).toHaveValue("");
    expect(screen.getByTestId("ai-setup")).toHaveTextContent("Your own OpenAI-compatible server");
    expect(screen.getByText(/nothing leaves this computer/)).toHaveClass("ai-privacy-cloud");

    await user.selectOptions(preset, "LM Studio");
    expect(screen.getByTestId("ai-setup")).toHaveTextContent("start the server in the Developer tab");
    expect(screen.getByText(/nothing leaves this computer/)).not.toHaveClass("ai-privacy-cloud");
    await user.selectOptions(preset, "Ollama");
    expect(screen.getByLabelText("Endpoint URL")).toHaveValue("http://localhost:11434/v1");
    expect(screen.getByLabelText("Model")).toHaveValue("qwen3-vl:4b");
  });

  it("never carries a saved key to another endpoint", async () => {
    const backend = await openPage("ai", {
      ai: { ...ENDPOINT, endpoint: "https://api.openai.com/v1", model: "gpt-5-mini", apiKey: "sk-openai" },
    });
    const key = screen.getByLabelText("API key");
    const preset = screen.getByLabelText("Preset");
    await user.selectOptions(preset, "OpenAI");
    expect(key).toHaveValue("sk-openai");

    await user.selectOptions(preset, "OpenRouter");
    expect(key).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Test connection" }));
    await waitFor(() =>
      expect(payloadsOf(backend, "ai_test_connection")).toMatchObject([
        { draft: { endpoint: "https://openrouter.ai/api/v1", apiKey: null } },
      ]),
    );

    await user.selectOptions(preset, "OpenAI");
    fill("API key", "sk-typed");
    await user.type(screen.getByLabelText("Endpoint URL"), "/other");
    expect(key).toHaveValue("");
    await user.click(save());
    await waitFor(() => expect(backend.ai.endpoint).toBe("https://api.openai.com/v1/other"));
    expect(backend.ai.apiKey).toBeNull();
  });

  it("reads a key again that a locked keychain kept back, without losing other edits", async () => {
    const backend = await openPage("ai", { ai: { ...ENDPOINT, apiKeyStorage: "locked" } });
    const key = screen.getByLabelText("API key");
    await waitFor(() => expect(commands(backend)).toContain("reload_api_key"));
    expect(key).toHaveValue("");
    await user.type(screen.getByLabelText("Model"), "-new");

    backend.ai = { ...backend.ai, apiKey: "sk-1", apiKeyStorage: "keychain" };
    await emit(SETTINGS_CHANGED_EVENT);
    await waitFor(() => expect(key).toHaveValue("sk-1"));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(backend.ai.model).toBe(`${ENDPOINT.model}-new`));
    expect(backend.ai.apiKey).toBe("sk-1");
  });

  it("asks for the key again as the AI page opens", async () => {
    await openPage("ai", { ai: { ...ENDPOINT, apiKeyStorage: "locked" }, unlockedKey: "sk-2" });
    await waitFor(() => expect(screen.getByLabelText("API key")).toHaveValue("sk-2"));
    expect(screen.getByTestId("ai-api-key-hint")).toHaveTextContent("kept in your system keychain");
  });

  it.each([
    ["the system keychain", "keychain", "kept in your system keychain, not in Grab-it's settings file"],
    ["a locked keychain", "locked", "could not open your system keychain, so a key saved in it is missing here"],
    ["the settings file", "settingsFile", "no keychain Grab-it can use, so it is kept in plain text in Grab-it's settings file"],
  ] as const)("says the key is kept in %s", async (_, apiKeyStorage, text) => {
    await openPage("ai", { ai: { ...DEFAULT_AI_PREFERENCES, apiKeyStorage } });
    const hint = screen.getByTestId("ai-api-key-hint");
    expect(hint).toHaveTextContent(text);
    expect(hint).toHaveTextContent("Only cloud providers need one. Leave it empty for LM Studio and Ollama.");
  });

  it("saves an emptied key as none, with Enter", async () => {
    const backend = await openPage("ai", { ai: { ...DEFAULT_AI_PREFERENCES, apiKey: "sk-old" } });
    fill("API key", "");
    await user.type(screen.getByLabelText("Model"), "{Enter}");
    await waitFor(() => expect(backend.ai.apiKey).toBeNull());
  });

  it("tests the connection with what was typed, saving nothing", async () => {
    const backend = await openPage("ai");
    fill("Model", "llava:13b");
    await user.click(screen.getByRole("button", { name: "Test connection" }));

    expect(await screen.findByText("Connected: qwen3-vl:4b (4.4B, Q4_K_M)")).toBeInTheDocument();
    expect(payloadsOf(backend, "ai_test_connection")).toMatchObject([{ draft: { model: "llava:13b" } }]);
    expect(commands(backend)).not.toContain("set_preferences");
    expect(save()).toBeEnabled();

    backend.testResult = "error: could not connect to http://localhost:11434/v1";
    await user.click(screen.getByRole("button", { name: "Test connection" }));
    expect(await screen.findByText(/could not connect to http:\/\/localhost:11434/)).toHaveClass("ai-result-error");
    expect(screen.queryByText(/^Connected/)).not.toBeInTheDocument();
  });

  it("lists the endpoint's models to pick from, keeping a typed ID", async () => {
    const backend = await openPage("ai", {
      ai: { ...ENDPOINT, endpoint: "https://openrouter.ai/api/v1", model: "openai/gpt-5-mini", apiKey: "sk-or-1" },
      models: ["openai/gpt-5-mini", "google/gemini-3-flash"],
    });
    await user.click(screen.getByRole("button", { name: "List models" }));

    expect(await screen.findByText("Found 2 models. Choose one that accepts images under Listed models, or type its ID.")).toBeInTheDocument();
    expect(payloadsOf(backend, "ai_list_models")).toEqual([{ endpoint: "https://openrouter.ai/api/v1", apiKey: "sk-or-1" }]);
    const menu = screen.getByLabelText("Listed models");
    expect(optionsOf(menu)).toEqual(["Choose a model…", "openai/gpt-5-mini", "google/gemini-3-flash"]);
    expect(menu).toHaveValue("openai/gpt-5-mini");

    fill("Model", "my/own-model");
    expect(menu).toHaveValue("");
    await user.selectOptions(menu, "google/gemini-3-flash");
    expect(screen.getByLabelText("Model")).toHaveValue("google/gemini-3-flash");
    expect(commands(backend)).not.toContain("set_preferences");

    await user.type(screen.getByLabelText("Endpoint URL"), "x");
    expect(menu).not.toBeInTheDocument();
  });

  it.each([
    ["the server lists none", [], "The server lists no models. Type the model's ID instead.", "ai-result-info"],
    ["the server does not answer", "The server did not answer.", "The server did not answer.", "ai-result-error"],
  ])("offers no Listed models when %s, and says so", async (_, models, message, kind) => {
    await openPage("ai", { ai: ENDPOINT, models });
    await user.click(screen.getByRole("button", { name: "List models" }));
    expect(await screen.findByText(message)).toHaveClass(kind);
    expect(screen.queryByLabelText("Listed models")).not.toBeInTheDocument();
  });

  it("names where the test goes for each provider, and offers List models only where the server lists them", async () => {
    await openPage("ai", { ai: ENDPOINT });
    const goesTo = screen.getByTestId("ai-destination");
    expect(goesTo).toHaveTextContent("to localhost:11434.");
    expect(screen.getByRole("button", { name: "List models" })).toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText("Preset"), "Anthropic");
    expect(screen.queryByRole("button", { name: "List models" })).not.toBeInTheDocument();
    expect(goesTo).toHaveTextContent("to api.anthropic.com.");
    fill("Endpoint URL", "");
    expect(goesTo).toHaveTextContent("to the endpoint.");
    await user.click(provider(/Claude Code/));
    expect(goesTo).toHaveTextContent("to Anthropic, through Claude Code.");
    await user.click(provider(/^Codex/));
    expect(goesTo).toHaveTextContent("to OpenAI, through Codex.");
  });

  it("re-describes every capture after confirmation, or says why it cannot", async () => {
    const backend = await openPage("ai", { ai: ENDPOINT, redescribeError: "the library is busy" });
    await user.click(screen.getByRole("button", { name: "Analyse all again…" }));
    expect(await screen.findByText("Describe 12 screenshots?")).toBeInTheDocument();
    expect(screen.getByText("This replaces the current descriptions.")).toBeInTheDocument();
    expect(payloadsOf(backend, "ai_capture_count")).toEqual([{ waiting: false }]);
    expect(commands(backend)).not.toContain("ai_redescribe_all");
    await user.click(screen.getByRole("button", { name: "Analyse all again" }));
    expect(await screen.findByText("the library is busy")).toBeInTheDocument();

    backend.redescribeError = undefined;
    await user.click(screen.getByRole("button", { name: "Analyse all again…" }));
    await user.click(await screen.findByRole("button", { name: "Analyse all again" }));
    expect(await screen.findByText(/Analysing every capture again/)).toBeInTheDocument();
    expect(payloadsOf(backend, "ai_redescribe_all")).toHaveLength(2);
  });

  it.each([
    [/Claude Code/, "claudeCode", "haiku", "haiku", /Claude Code sends your screenshots.*to Anthropic/],
    [/^Codex/, "codex", "", "Codex default", /Codex sends your screenshots.*to OpenAI/],
  ] as const)("picks %s, hiding the endpoint's fields, and saves it with Save", async (name, value, model, placeholder, privacy) => {
    const backend = await openPage("ai", { ai: { ...DEFAULT_AI_PREFERENCES, enabled: true } });
    expect(provider(/OpenAI-compatible endpoint/)).toBeChecked();
    await user.click(provider(name));

    expect(provider(name)).toBeChecked();
    expect(screen.queryByLabelText("Endpoint URL")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("API key")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Model")).toHaveValue(model);
    expect(screen.getByLabelText("Model")).toHaveAttribute("placeholder", placeholder);
    expect(screen.getByText(privacy)).toHaveClass("ai-privacy-cloud");
    expect(screen.queryByTestId("ai-missing")).not.toBeInTheDocument();
    expect(commands(backend)).not.toContain("set_preferences");
    await user.click(save());
    await waitFor(() => expect(backend.ai).toEqual({ ...DEFAULT_AI_PREFERENCES, enabled: true, provider: value }));

    await user.click(provider(/OpenAI-compatible endpoint/));
    expect(screen.getByLabelText("Endpoint URL")).toHaveValue("http://localhost:11434/v1");
  });

  it.each([
    ["Claude Code", "claudeCode", "claude", { claudePath: null }, /^Codex/],
    ["Codex", "codex", "codex", { codexPath: null }, /Claude Code/],
  ] as const)("says when %s is chosen but not installed", async (name, value, command, paths, other) => {
    await openPage("ai", { ai: { ...ENDPOINT, provider: value }, ...paths });
    expect(screen.getByTestId("ai-missing")).toHaveTextContent(`cannot find ${name}: there is no ${command} command`);
    for (const choice of [/OpenAI-compatible endpoint/, other]) {
      await user.click(provider(choice));
      expect(screen.queryByTestId("ai-missing")).not.toBeInTheDocument();
    }
  });

  it("saves another model for Claude Code and Codex", async () => {
    const backend = await openPage("ai", { ai: CLAUDE });
    fill("Model", "sonnet");
    await user.click(save());
    await waitFor(() => expect(backend.ai).toMatchObject({ provider: "claudeCode", claudeModel: "sonnet" }));

    await user.click(provider(/^Codex/));
    await user.type(screen.getByLabelText("Model"), "gpt-5-mini{Enter}");
    await waitFor(() =>
      expect(backend.ai).toMatchObject({ provider: "codex", codexModel: "gpt-5-mini", claudeModel: "sonnet" }),
    );
  });
});

describe("SettingsWindow appearance", () => {
  const SAVED: Appearance = { textScale: 110, hubScale: 110, popupCorner: "bottomLeft", popupSeconds: 8 };

  it("saves the text sizes on release, and the popup's corner and time at once", async () => {
    const backend = await openPage("appearance", { appearance: SAVED });
    const window = screen.getByRole("slider", { name: "Grab-it window" });
    expect(window).toHaveValue("110");
    expect(screen.getByText("110%", { selector: "[data-for='text-scale']" })).toBeInTheDocument();

    fireEvent.change(window, { target: { value: "125" } });
    expect(screen.getByText("125%", { selector: "[data-for='text-scale']" })).toBeInTheDocument();
    expect(commands(backend)).not.toContain("set_appearance");
    fireEvent.pointerUp(window);
    await waitFor(() => expect(backend.appearance).toEqual({ ...SAVED, textScale: 125 }));

    const hub = screen.getByLabelText("Menu bar hub");
    await waitFor(() => expect(hub).toBeEnabled());
    fireEvent.change(hub, { target: { value: "95" } });
    fireEvent.keyUp(hub, { key: "ArrowLeft" });
    await waitFor(() => expect(backend.appearance).toEqual({ ...SAVED, textScale: 125, hubScale: 95 }));

    const topRight = screen.getByLabelText("Top right");
    await waitFor(() => expect(topRight).toBeEnabled());
    await user.click(topRight);
    await waitFor(() => expect(topRight).toBeChecked());
    await user.selectOptions(screen.getByLabelText("Show it for"), "Until I close it");
    await waitFor(() =>
      expect(backend.appearance).toEqual({ textScale: 125, hubScale: 95, popupCorner: "topRight", popupSeconds: 0 }),
    );
  });

  it("keeps the popup's corner and says why when it cannot be saved", async () => {
    await openPage("appearance", { appearance: SAVED, setError: "disk full" });
    await user.click(screen.getByLabelText("Top right"));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("disk full"));
    expect(screen.getByLabelText("Bottom left")).toBeChecked();
  });

  it("keeps the focus and counts every key while earlier changes are still saving", async () => {
    const backend = await openPage("appearance", { appearance: SAVED });
    let save = () => {};
    backend.hold = new Promise((resolve) => (save = resolve));
    const slider = screen.getByRole("slider", { name: "Grab-it window" });
    slider.focus();
    for (const value of ["115", "120", "125"]) {
      fireEvent.change(slider, { target: { value } });
      fireEvent.keyUp(slider, { key: "ArrowRight" });
    }
    const corner = screen.getByLabelText("Top right");
    expect([slider, corner].map((control) => (control as HTMLInputElement).disabled)).toEqual([false, false]);
    expect(slider).toHaveFocus();
    await user.click(corner);
    save();
    await waitFor(() => expect(backend.appearance).toEqual({ ...SAVED, textScale: 125, popupCorner: "topRight" }));
    await waitFor(() => expect(corner).toBeChecked());
    expect(slider).toHaveValue("125");
  });

  it("keeps a text size that was reset after a drag", async () => {
    const backend = await openPage("appearance", { appearance: SAVED });
    const slider = screen.getByRole("slider", { name: "Grab-it window" });
    fireEvent.change(slider, { target: { value: "125" } });
    fireEvent.pointerUp(slider);
    await waitFor(() => expect(backend.appearance?.textScale).toBe(125));
    await waitFor(() => expect(slider).toBeEnabled());

    backend.appearance = SAVED;
    await emit(APPEARANCE_CHANGED_EVENT, SAVED);
    await waitFor(() => expect(slider).toHaveValue("110"));
    fireEvent.keyUp(slider, { key: "Tab" });
    fireEvent.blur(slider);
    expect(slider).toHaveValue("110");
    expect(payloadsOf(backend, "set_appearance")).toHaveLength(1);
  });

  it("says when the desktop decides where the popup appears", async () => {
    await openPage("appearance", { appearance: SAVED, positionIgnored: true });
    expect(await screen.findByText(/Has no effect on this Wayland desktop/)).toBeInTheDocument();
    expect(screen.queryByText("Which corner of the screen the popup appears in.")).not.toBeInTheDocument();
  });

  it("moves the slider when a keyboard shortcut changes the text size", async () => {
    await openPage("appearance", { appearance: SAVED });
    expect(screen.getByText(/Ctrl\+\+, Ctrl\+− and Ctrl\+0 change it too/)).toBeInTheDocument();
    await emit(APPEARANCE_CHANGED_EVENT, { ...SAVED, textScale: 115 });
    await waitFor(() => expect(screen.getByLabelText("Grab-it window")).toHaveValue("115"));
    expect(screen.getByText("115%", { selector: "[data-for='text-scale']" })).toBeInTheDocument();
  });
});

describe("SettingsWindow recording", () => {
  const BUILT_IN: Microphone = { id: "alsa_input.pci-analog-stereo", name: "Built-in Audio", isDefault: true };
  const YETI: Microphone = { id: "alsa_input.usb-yeti", name: "Yeti Stereo Microphone", isDefault: false };

  const audio = () => screen.getByLabelText("Audio");
  const microphone = () => screen.queryByLabelText("Microphone");

  it("keeps choices made on the capture toolbar while the page is open", async () => {
    const backend = await openPage("recording");
    backend.recording = { ...DEFAULT_RECORDING, audio: "microphone", countdown: 10 };
    await emit(SETTINGS_CHANGED_EVENT);
    await waitFor(() => expect(audio()).toHaveValue("microphone"));
    await user.click(screen.getByRole("switch", { name: /Show clicks/ }));
    await waitFor(() =>
      expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "microphone", countdown: 10, showClicks: true }),
    );
  });

  it("records MP4 at high quality and 30 fps with the cursor by default, and saves each change at once", async () => {
    const backend = await openPage("recording");
    expect(screen.getByRole("heading", { level: 1, name: "Recording" })).toBeInTheDocument();
    expect(screen.getByText("Changes save as you make them.")).toBeInTheDocument();
    const choice = (name: string) => screen.getByLabelText<HTMLInputElement>(name);
    const cursor = screen.getByRole("switch", { name: /Show cursor/ });
    const clicks = screen.getByRole("switch", { name: /Show clicks/ });
    const keystrokes = screen.getByRole("switch", { name: /Show keystrokes/ });
    for (const name of ["MP4 video", "High", "30 fps"]) expect(choice(name)).toBeChecked();
    expect(cursor).toBeChecked();
    expect(clicks).not.toBeChecked();
    expect(keystrokes).not.toBeChecked();
    expect(screen.getByText(keystrokesHint(false))).toBeInTheDocument();
    expect(screen.getByText("Ready. Videos are encoded with libopenh264 by /usr/bin/ffmpeg.")).toBeInTheDocument();
    const countdown = screen.getByLabelText("Countdown");
    expect(countdown).toHaveValue(String(DEFAULT_RECORDING.countdown));
    expect(optionsOf(countdown)).toEqual(["Off", "3 seconds", "5 seconds", "10 seconds"]);

    let saved: RecordingSettings = DEFAULT_RECORDING;
    const steps: [change: () => Promise<void>, Partial<RecordingSettings>][] = [
      [() => user.click(choice("Medium")), { quality: "medium" }],
      [() => user.click(choice("Full size")), { size: "full" }],
      [() => user.click(choice("60 fps")), { fps: 60 }],
      [() => user.click(cursor), { showCursor: false }],
      [() => user.click(clicks), { showClicks: true }],
      [() => user.click(keystrokes), { showKeystrokes: true }],
      [() => user.click(clicks), { showClicks: false }],
      [() => user.selectOptions(countdown, "10 seconds"), { countdown: 10 }],
    ];
    for (const [change, expected] of steps) {
      await change();
      saved = { ...saved, ...expected };
      await waitFor(() => expect(backend.recording).toEqual(saved));
      await waitFor(() => expect(countdown).toBeEnabled());
    }
    for (const name of ["Medium", "60 fps"]) expect(choice(name)).toBeChecked();
    expect(cursor).not.toBeChecked();
    expect(clicks).not.toBeChecked();
    expect(keystrokes).toBeChecked();
    expect(countdown).toHaveValue("10");
  });

  it("offers a GIF no quality, 60 fps, ffmpeg or sound, but still the cursor, clicks and keystrokes", async () => {
    const recording: RecordingSettings = {
      ...DEFAULT_RECORDING,
      audio: "microphone",
      microphone: "Mic",
      removeNoise: true,
      showCursor: false,
      showClicks: true,
      showKeystrokes: true,
    };
    const backend = await openPage("recording", { recording });
    expect(screen.getByTestId("ffmpeg-status")).toBeInTheDocument();
    await user.click(screen.getByLabelText("GIF"));
    await waitFor(() => expect(backend.recording).toEqual({ ...recording, format: "gif" }));

    await waitFor(() => expect(screen.queryByLabelText("High")).not.toBeInTheDocument());
    expect(screen.queryByLabelText("60 fps")).not.toBeInTheDocument();
    expect(screen.queryByTestId("ffmpeg-status")).not.toBeInTheDocument();
    expect(screen.getByText("GIFs are silent. Choose MP4 video to record sound.")).toBeInTheDocument();
    expect(audio()).toBeDisabled();
    expect(microphone()).toBeDisabled();
    const noise = screen.getByRole("switch", { name: /Remove background noise/ });
    expect(noise).toBeDisabled();
    expect(noise).not.toBeChecked();

    const cursor = screen.getByRole("switch", { name: /Show cursor/ });
    expect(cursor).toBeEnabled();
    expect(cursor).not.toBeChecked();
    for (const name of [/Show clicks/, /Show keystrokes/]) {
      const toggle = screen.getByRole("switch", { name });
      expect(toggle).toBeEnabled();
      expect(toggle).toBeChecked();
    }
  });

  it("keeps the saved recording settings and says why when a change cannot be saved", async () => {
    await openPage("recording", { setError: "disk full" });
    await user.click(screen.getByLabelText("Medium"));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("disk full"));
    expect(screen.getByLabelText("High")).toBeChecked();
    expect(screen.getByLabelText("Medium")).toBeEnabled();
  });

  it("follows ffmpeg from its download to ready", async () => {
    await openPage("recording", { ffmpeg: { state: "missing" } });
    const row = screen.getByTestId("ffmpeg-status");
    expect(row).toHaveTextContent("ffmpeg is set up when Grab-it starts, or when you choose MP4.");

    const steps: [FfmpegStatus, text: string][] = [
      [{ state: "downloading", downloaded: 2 * MB, total: 0 }, "Downloading ffmpeg… 2.0 MB"],
      [{ state: "downloading", downloaded: 25, total: 100 }, "Downloading ffmpeg… 25%"],
      [{ state: "checking" }, "Finding the best video encoder…"],
      [{ state: "ready", path: "/opt/ffmpeg", encoder: "h264_nvenc" }, "Ready. Videos are encoded with h264_nvenc by /opt/ffmpeg."],
    ];
    for (const [status, text] of steps) {
      await emit(FFMPEG_STATUS_EVENT, status);
      await waitFor(() => expect(row).toHaveTextContent(text));
      const progress = row.querySelector("progress");
      if (text.endsWith("%")) expect(progress).toHaveAttribute("value", "25");
      else expect(progress).toBeNull();
    }
    expect(within(row).queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });

  it("offers Retry when ffmpeg could not be set up", async () => {
    const backend = await openPage("recording", {
      ffmpeg: { state: "failed", message: "could not download ffmpeg: offline" },
      ffmpegRetryError: "ffmpeg is already being set up",
    });
    expect(screen.getByText(/Could not set up ffmpeg: could not download ffmpeg: offline/)).toBeInTheDocument();
    const retry = screen.getByRole("button", { name: "Retry" });
    await user.click(retry);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("ffmpeg is already being set up"));
    expect(retry).toBeInTheDocument();

    backend.ffmpegRetryError = undefined;
    await user.click(retry);
    expect(await screen.findByText("Downloading ffmpeg… 0.0 MB")).toBeInTheDocument();
    expect(retry).not.toBeInTheDocument();
  });

  it("says how to install ffmpeg where it cannot be downloaded, and looks again on Retry", async () => {
    await openPage("recording", {
      ffmpeg: { state: "notInstalled", install: "brew install ffmpeg" },
      ffmpegAfterRetry: { state: "checking" },
    });
    expect(screen.getByText("brew install ffmpeg").tagName).toBe("CODE");
    expect(screen.getByTestId("ffmpeg-status")).toHaveTextContent(
      "MP4 needs ffmpeg. Install it with brew install ffmpeg, then press Retry. Until then, recordings are saved as GIFs.",
    );
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Finding the best video encoder…")).toBeInTheDocument();
  });

  it("records no sound by default, then the microphone, system sound or both as chosen", async () => {
    const backend = await openPage("recording", { microphones: [BUILT_IN, YETI] });
    expect(audio()).toHaveValue("none");
    expect(optionsOf(audio())).toEqual(["None", "Microphone", "System sound", "Microphone and system sound"]);
    expect(microphone()).not.toBeInTheDocument();

    await user.selectOptions(audio(), "microphone");
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "microphone", microphone: null }));
    const picker = await screen.findByLabelText("Microphone");
    expect(picker).toHaveValue("");
    expect(optionsOf(picker)).toEqual(["System default (Built-in Audio)", "Built-in Audio", "Yeti Stereo Microphone"]);
    await user.selectOptions(picker, "Yeti Stereo Microphone");
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "microphone", microphone: YETI.id }));
    await user.selectOptions(picker, "System default (Built-in Audio)");
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "microphone", microphone: null }));

    await user.selectOptions(audio(), "system");
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "system" }));
    expect(microphone()).not.toBeInTheDocument();
    await user.selectOptions(audio(), "both");
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "both" }));
    expect(microphone()).toBeInTheDocument();
  });

  it.each([
    ["none", ["None", "Microphone"]],
    ["both", ["None", "Microphone", "Microphone and system sound"]],
  ] as const)("hides system sound where it cannot be recorded, with %s saved", async (saved, choices) => {
    await openPage("recording", { systemSound: false, recording: { ...DEFAULT_RECORDING, audio: saved } });
    expect(optionsOf(audio())).toEqual(choices);
    expect(audio()).toHaveValue(saved);
  });

  it("removes background noise from the microphone, and is off without one", async () => {
    const backend = await openPage("recording", { recording: { ...DEFAULT_RECORDING, audio: "microphone" } });
    const noise = screen.getByRole("switch", { name: /Remove background noise/ });
    expect(noise).toBeEnabled();
    expect(noise).not.toBeChecked();
    await user.click(noise);
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "microphone", removeNoise: true }));
    expect(noise).toBeChecked();

    await user.selectOptions(audio(), "none");
    await waitFor(() => expect(backend.recording).toEqual({ ...DEFAULT_RECORDING, audio: "none", removeNoise: true }));
    expect(noise).toBeDisabled();
    expect(noise).not.toBeChecked();
    expect(screen.getByText("Choose a microphone under Audio first.")).toBeInTheDocument();
  });

  it("says why no microphone was found", async () => {
    const microphoneNote = "No microphones found. Your sound server is not running.";
    await openPage("recording", { recording: { ...DEFAULT_RECORDING, audio: "microphone" }, microphoneNote });
    expect(await screen.findByText(microphoneNote)).toBeInTheDocument();
    expect(optionsOf(microphone()!)).toEqual(["System default"]);
  });

  it("keeps a chosen microphone that is not connected", async () => {
    await openPage("recording", {
      recording: { ...DEFAULT_RECORDING, audio: "microphone", microphone: "USB Headset" },
      microphones: [BUILT_IN],
    });
    expect(microphone()).toHaveValue("USB Headset");
    expect(optionsOf(microphone()!)).toEqual(["System default (Built-in Audio)", "Built-in Audio", "USB Headset (not connected)"]);
  });
});

describe("SettingsWindow webcam", () => {
  const WITH_WEBCAM: RecordingSettings = { ...DEFAULT_RECORDING, showWebcam: true };
  let media: FakeMedia | null = null;

  afterEach(() => {
    media?.restore();
    media = null;
  });

  it("leaves the webcam out by default, and asks for the camera when it is turned on", async () => {
    media = fakeMedia({
      devices: [camera("", "")],
      devicesAfterOpen: [camera("cam-front", "FaceTime HD Camera"), camera("cam-usb", "USB Webcam")],
    });
    const backend = await openPage("recording");
    const webcam = screen.getByRole("switch", { name: /Show webcam/ });
    expect(webcam).not.toBeChecked();
    for (const label of ["Camera", "Webcam shape", "Background", /Mirror webcam/]) {
      expect(screen.queryByLabelText(label)).not.toBeInTheDocument();
    }
    expect(media.requests).toEqual([]);

    await user.click(webcam);
    await waitFor(() => expect(backend.recording).toEqual(WITH_WEBCAM));
    await waitFor(() =>
      expect(backend.rememberedCameras).toEqual([
        { id: "cam-front", name: "FaceTime HD Camera" },
        { id: "cam-usb", name: "USB Webcam" },
      ]),
    );
    expect(media.requests).toHaveLength(1);
    expect(media.stopped).toBe(1);
    const picker = screen.getByLabelText("Camera");
    await waitFor(() => expect(optionsOf(picker)).toEqual(["System default", "FaceTime HD Camera", "USB Webcam"]));
    expect(picker).toHaveValue("");

    await user.selectOptions(picker, "USB Webcam");
    await waitFor(() => expect(backend.recording).toEqual({ ...WITH_WEBCAM, camera: "cam-usb" }));

    const shape = screen.getByLabelText("Webcam shape");
    expect(shape).toHaveValue("squircle");
    expect(optionsOf(shape)).toEqual(["Squircle", "Round", "Arch", "Pill", "Wide", "Blob (moves)"]);
    await user.selectOptions(shape, "Arch");
    await waitFor(() => expect(backend.recording).toEqual({ ...WITH_WEBCAM, camera: "cam-usb", webcamShape: "arch" }));

    const mirror = screen.getByRole("switch", { name: /Mirror webcam/ });
    expect(mirror).toBeChecked();
    await user.click(mirror);
    await waitFor(() =>
      expect(backend.recording).toEqual({ ...WITH_WEBCAM, camera: "cam-usb", webcamShape: "arch", mirrorWebcam: false }),
    );

    await user.selectOptions(picker, "System default");
    await waitFor(() => expect(backend.recording).toEqual({ ...WITH_WEBCAM, webcamShape: "arch", mirrorWebcam: false }));
  });

  it("lists the cameras without asking when the webcam is already on, and keeps a camera that is gone", async () => {
    media = fakeMedia({ devices: [camera("cam-front", "FaceTime HD Camera")] });
    const backend = await openPage("recording", { recording: { ...WITH_WEBCAM, camera: "cam-old", webcamShape: "pill" } });
    const picker = screen.getByLabelText("Camera");
    await waitFor(() =>
      expect(optionsOf(picker)).toEqual(["System default", "FaceTime HD Camera", "Saved camera (not connected)"]),
    );
    expect(backend.rememberedCameras).toEqual([{ id: "cam-front", name: "FaceTime HD Camera" }]);
    expect(picker).toHaveValue("cam-old");
    expect(screen.getByLabelText("Webcam shape")).toHaveValue("pill");
    expect(media.requests).toEqual([]);
  });

  it("offers only the system default where the window cannot list cameras", async () => {
    await openPage("recording", { recording: WITH_WEBCAM });
    expect(optionsOf(screen.getByLabelText("Camera"))).toEqual(["System default"]);
  });

  it("blurs the webcam background by the amount chosen", async () => {
    const backend = await openPage("recording", { recording: WITH_WEBCAM });
    const background = screen.getByLabelText("Background");
    expect(background).toHaveValue("none");
    expect(optionsOf(background)).toEqual(["None", "Blur", "Colour"]);
    expect(screen.queryByLabelText("Blur amount")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Colour")).not.toBeInTheDocument();

    await user.selectOptions(background, "Blur");
    await waitFor(() => expect(backend.recording).toEqual({ ...WITH_WEBCAM, webcamBackground: "blur" }));
    const amount = await screen.findByLabelText("Blur amount");
    expect(amount).toHaveValue("50");
    expect(amount).toHaveAttribute("min", "1");
    fireEvent.change(amount, { target: { value: "80" } });
    expect(screen.getByText("80%")).toBeInTheDocument();
    expect(backend.recording?.webcamBlur).toBe(50);
    fireEvent.pointerUp(amount);
    await waitFor(() => expect(backend.recording).toEqual({ ...WITH_WEBCAM, webcamBackground: "blur", webcamBlur: 80 }));
  });

  describe("background colour", () => {
    fakeTimersInEachTest();

    it("is saved once the picking stops, or as soon as the field is left", async () => {
      const recording: RecordingSettings = { ...WITH_WEBCAM, webcamBackground: "color" };
      const backend = mockBackend({ recording });
      render(<SettingsWindow section="recording" />);
      const color = await screen.findByLabelText("Colour");
      expect(color).toHaveValue("#202124");
      expect(screen.queryByLabelText("Blur amount")).not.toBeInTheDocument();
      const saves = () => payloadsOf(backend, "set_recording");

      fireEvent.change(color, { target: { value: "#112233" } });
      await pass(399);
      fireEvent.change(color, { target: { value: "#336699" } });
      await pass(399);
      expect(saves()).toEqual([]);
      await pass(1);
      expect(saves()).toEqual([{ recording: { ...recording, webcamBackgroundColor: "#336699" } }]);

      await waitFor(() => expect(color).toBeEnabled());
      fireEvent.change(color, { target: { value: "#aabbcc" } });
      fireEvent.blur(color);
      await pass(0);
      expect(backend.recording).toEqual({ ...recording, webcamBackgroundColor: "#aabbcc" });
      await pass(400);
      expect(saves()).toHaveLength(2);
    });
  });
});

describe("listCameras", () => {
  let media: FakeMedia | null = null;

  afterEach(() => {
    media?.restore();
    media = null;
  });

  it("numbers cameras whose names are hidden and leaves out other devices", async () => {
    media = fakeMedia({
      devices: [camera("a", ""), { kind: "audioinput", deviceId: "mic", label: "Mic" }, camera("b", "Desk Cam")],
    });
    expect(await listCameras()).toEqual({
      cameras: [
        { id: "a", name: "Camera 1" },
        { id: "b", name: "Desk Cam" },
      ],
      named: false,
    });
  });

  it("keeps the numbered names when the camera is refused", async () => {
    media = fakeMedia({ devices: [camera("a", "")], fail: { name: "NotAllowedError" } });
    expect(await listCameras(true)).toEqual({ cameras: [{ id: "a", name: "Camera 1" }], named: false });
    expect(media.requests).toHaveLength(1);
  });

  it("is empty where the window has no media devices", async () => {
    expect(await listCameras(true)).toEqual({ cameras: [], named: false });
  });
});

describe("SettingsWindow storage", () => {
  const kept: Retention = { image: null, gif: 90, video: 30, removal: "trash" };

  it("says how many old files cleanup leaves because Grab-it may not have made them", async () => {
    await openPage("storage", { retention: kept, unproven: 3 });
    expect(await screen.findByTestId("unproven-hint")).toHaveTextContent(
      "3 more items stay, because Grab-it can't tell whether it made them.",
    );
  });

  it("shows each kind's Keep setting with its count, size and what is due", async () => {
    const backend = await openPage("storage", { retention: kept });
    expect(screen.queryByTestId("unproven-hint")).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1, name: "Storage" })).toBeInTheDocument();
    expect(screen.getByText("Changes save as you make them.")).toBeInTheDocument();

    const screenshots = screen.getByLabelText("Screenshots");
    expect(screenshots).toHaveValue("");
    expect(screen.getByLabelText("GIFs")).toHaveValue("90");
    expect(screen.getByLabelText("Videos")).toHaveValue("30");
    expect(screen.getByTestId("keep-image-hint")).toHaveTextContent("1,102 screenshots · 412 MB · never removed");
    expect(screen.getByTestId("keep-gif-hint")).toHaveTextContent("96 GIFs · 1.1 GB · 255 MB older than 90 days");
    expect(screen.getByTestId("keep-video-hint")).toHaveTextContent("86 videos · 4.7 GB · 3.7 GB older than 30 days");
    expect(optionsOf(screenshots)).toEqual(["For 1 week", "For 30 days", "For 90 days", "For 1 year", "Forever"]);
    expect(screen.getByLabelText("Remove items by")).toHaveValue("trash");
    expect(screen.getByText(/Starred, tagged, noted and annotated items are never removed/)).toBeInTheDocument();

    backend.usage.video = { count: 87, bytes: 4.8 * GB };
    await emit(LIBRARY_CHANGED_EVENT);
    await waitFor(() => expect(screen.getByTestId("keep-video-hint")).toHaveTextContent("87 videos · 4.8 GB"));
  });

  it("saves a longer Keep setting at once, keeping the saved one when that fails", async () => {
    const backend = await openPage("storage", { retention: kept, setError: "disk full" });
    const gifs = screen.getByLabelText("GIFs");
    await user.selectOptions(gifs, "Forever");
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("disk full"));
    expect(gifs).toHaveValue("90");

    backend.setError = undefined;
    await user.selectOptions(gifs, "Forever");
    await waitFor(() => expect(backend.retention).toEqual({ ...kept, gif: null }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("keep-gif-hint")).toHaveTextContent("never removed"));
  });

  it("asks before a shorter Keep setting removes items, then saves it", async () => {
    const backend = await openPage("storage", { retention: kept });
    const videos = screen.getByLabelText("Videos");
    await user.selectOptions(videos, "For 1 week");

    const dialog = await screen.findByRole("dialog", { name: "Keep videos for 1 week?" });
    expect(dialog).toHaveTextContent("72 videos (3.7 GB) are older and will be moved to the Trash at the next cleanup.");
    expect(commands(backend)).not.toContain("set_retention");
    expect(payloadsOf(backend, "library_storage").pop()).toEqual({ candidate: { ...kept, video: 7 } });

    await user.click(within(dialog).getByRole("button", { name: "Keep for 1 week" }));
    await waitFor(() => expect(backend.retention).toEqual({ ...kept, video: 7 }));
    expect(dialog).not.toBeInTheDocument();
    await waitFor(() => expect(videos).toHaveValue("7"));
  });

  it("says a permanent delete in the confirmation, and keeps the setting when it is cancelled", async () => {
    const backend = await openPage("storage", { retention: { ...kept, removal: "permanent" } });
    const gifs = screen.getByLabelText("GIFs");
    await user.selectOptions(gifs, "For 30 days");

    const dialog = await screen.findByRole("dialog", { name: "Keep GIFs for 30 days?" });
    expect(dialog).toHaveTextContent("12 GIFs (255 MB) are older and will be deleted permanently at the next cleanup.");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(dialog).not.toBeInTheDocument();
    expect(commands(backend)).not.toContain("set_retention");
    expect(gifs).toHaveValue("90");
  });

  it("saves a shorter Keep setting at once when it removes nothing", async () => {
    const backend = await openPage("storage");
    expect(backend.retention).toEqual({ image: null, gif: null, video: null, removal: "trash" });
    await user.selectOptions(screen.getByLabelText("Screenshots"), "For 1 year");
    await waitFor(() => expect(backend.retention).toEqual({ ...DEFAULT_RETENTION, image: 365 }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("keep-image-hint")).toHaveTextContent("nothing older than 1 year"));
  });

  it("still asks before a shorter Keep setting when sizes cannot be read", async () => {
    const backend = await openPage("storage", { storageFails: true, retention: kept });
    expect(screen.queryByTestId("keep-gif-hint")).not.toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText("GIFs"), "For 30 days");
    const dialog = await screen.findByRole("dialog", { name: "Keep GIFs for 30 days?" });
    expect(dialog).toHaveTextContent("GIFs older than 30 days will be moved to the Trash at the next cleanup.");
    expect(commands(backend)).not.toContain("set_retention");
  });

  it("saves how items are removed", async () => {
    const backend = await openPage("storage", { retention: kept });
    await user.selectOptions(screen.getByLabelText("Remove items by"), "Deleting permanently");
    await waitFor(() => expect(backend.retention).toEqual({ ...kept, removal: "permanent" }));
    expect(await screen.findByText(/gone for good/)).toBeInTheDocument();
  });

  it("purges the picked kinds now, whatever the Keep settings say", async () => {
    const backend = await openPage("storage", { retention: kept });
    await user.click(screen.getByRole("button", { name: "Purge…" }));
    const dialog = await screen.findByRole("dialog", { name: "Purge now" });
    await waitFor(() =>
      expect(dialog).toHaveTextContent("Removes 1,284 items (6.2 GB) now, whatever your Keep settings say."),
    );
    expect(within(dialog).getByLabelText("Screenshots")).toBeChecked();

    await user.click(within(dialog).getByLabelText("Screenshots"));
    await user.click(within(dialog).getByLabelText("GIFs"));
    expect(dialog).toHaveTextContent("Removes 86 items (4.7 GB) now");
    await user.click(within(dialog).getByRole("button", { name: "Move to Trash" }));

    await screen.findByRole("dialog", { name: "Cleanup done" });
    expect(payloadsOf(backend, "library_clean_up")).toEqual([
      {
        removal: "trash",
        confirmed: { count: 86, bytes: 4.7 * GB },
        retention: { image: null, gif: null, video: 0, removal: "trash" },
      },
    ]);
    expect(backend.retention).toEqual(kept);
  });
});

describe("SettingsWindow updates", () => {
  it("starts on Stable, switches to Edge at once and back, saying a newer version stays", async () => {
    const backend = await openPage("general");
    const channel = screen.getByRole("combobox", { name: "Update channel" });
    expect(channel).toHaveValue("stable");
    expect(optionsOf(channel)).toEqual(["Stable", "Edge"]);
    expect(channel).toHaveAccessibleDescription("Get updates after they’ve been tried on Edge.");

    await user.selectOptions(channel, "Edge");
    await waitFor(() => expect(channel).toHaveValue("edge"));
    expect(channel).toHaveAccessibleDescription("Get new features and fixes sooner. You may run into bugs.");
    expect(screen.getByRole("status")).toHaveTextContent("Saved.");

    await user.selectOptions(channel, "Stable");
    await waitFor(() => expect(channel).toHaveValue("stable"));
    expect(channel).toHaveAccessibleDescription(/you’ll keep your current version until a newer Stable release is available/);
    expect(screen.getByText(/you’ll keep your current version/)).toHaveAttribute("aria-live", "polite");
    expect(payloadsOf(backend, "set_update_channel")).toEqual([{ channel: "edge" }, { channel: "stable" }]);
  });

  it("keeps the channel and says why when it cannot switch", async () => {
    await openPage("general", { updateChannel: "edge", setError: "Wait for the update to finish installing, then switch." });
    const channel = screen.getByLabelText("Update channel");
    expect(channel).toHaveValue("edge");
    await user.selectOptions(channel, "Stable");
    expect(await screen.findByText("Wait for the update to finish installing, then switch.")).toBe(screen.getByRole("status"));
    expect(channel).toHaveValue("edge");
    expect(screen.queryByText(/you’ll keep your current version/)).not.toBeInTheDocument();
  });
});

describe("SettingsWindow AI agents", () => {
  const CLAUDE_SKILL = "/home/me/.claude/skills/grab-it/SKILL.md";

  it("installs the skill and says where, or why it could not", async () => {
    const backend = await openPage("agents", { installError: `could not write ${CLAUDE_SKILL}: permission denied` });
    expect(screen.getByRole("heading", { level: 1, name: "AI integration" })).toBeInTheDocument();
    const hint = screen.getByTestId("agent-skill");
    expect(hint).toHaveTextContent("~/.agents/skills and ~/.claude/skills");
    const install = screen.getByRole("button", { name: "Install skill" });

    await user.click(install);
    await waitFor(() => expect(hint).toHaveTextContent("permission denied"));
    expect(install).toBeEnabled();
    expect(install).toHaveTextContent("Install skill");

    backend.installError = undefined;
    await user.click(install);
    await waitFor(() => expect(hint).toHaveTextContent("Installed in ~/.agents/skills and ~/.claude/skills."));
    expect(install).toHaveTextContent("Reinstall skill");
  });

  it.each([
    ["where it is", true, "Installed in ~/.claude/skills.", "Reinstall skill"],
    [
      "to install again once Grab-it has moved",
      false,
      "The installed skill is older, or for Grab-it in another place. Install it again.",
      "Install skill",
    ],
  ])("says of an installed skill %s", async (_, skillCurrent, hint, button) => {
    await openPage("agents", { skillInstalled: [CLAUDE_SKILL], skillCurrent });
    expect(screen.getByTestId("agent-skill")).toHaveTextContent(hint);
    expect(screen.getByRole("button", { name: button })).toBeInTheDocument();
  });
});
