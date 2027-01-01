import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { PermissionStatus } from "../app/bindings";
import { DEFAULT_AI_PREFERENCES, type AiPreferences } from "../settings/api";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";
import { mockCommands, type CommandCall } from "../test/mockCommands";
import { testSettings } from "../test/settingsFixture";
import { POLL_MS } from "./PermissionsPage";
import WelcomeWindow from "./WelcomeWindow";

const aiEvents = vi.hoisted(() => ({ listeners: new Set<() => void>() }));
vi.mock("../library/api", () => ({
  onAiStatus: async (callback: () => void) => {
    aiEvents.listeners.add(callback);
    return () => { aiEvents.listeners.delete(callback); };
  },
}));

const HOTKEYS = testSettings().hotkeys;

const NOTHING_ASKED: PermissionStatus = {
  screenRecording: "notAsked",
  inputMonitoring: "notAsked",
  microphone: "notAsked",
  camera: "notAsked",
  resume: false,
  askedThisLaunch: false,
};

const WAITING_FOR_RESTART: PermissionStatus = {
  screenRecording: "off",
  inputMonitoring: "off",
  microphone: "allowed",
  camera: "allowed",
  resume: true,
  askedThisLaunch: false,
};

const ALL_ALLOWED: PermissionStatus = {
  screenRecording: "allowed",
  inputMonitoring: "allowed",
  microphone: "allowed",
  camera: "allowed",
  resume: false,
  askedThisLaunch: false,
};

function mockBackend(
  options: {
    failSettings?: boolean;
    failOpen?: string;
    ai?: Partial<AiPreferences>;
    showInDock?: boolean;
    permissions?: PermissionStatus;
    failPermissions?: boolean;
    afterAllowAll?: PermissionStatus;
    fail?: Record<string, string>;
    hotkeyProblems?: string[];
    printScreen?: { on: boolean; staysOn?: boolean; failFix?: string };
  } = {},
) {
  return mockCommands(
    {
      permission_status: () => {
        if (options.failPermissions) throw "no status";
        return options.permissions ?? ALL_ALLOWED;
      },
      permission_request_all: () => {
        const why = options.fail?.permission_request_all;
        if (why) throw why;
        if (options.afterAllowAll) options.permissions = options.afterAllowAll;
        return options.permissions ?? ALL_ALLOWED;
      },
      hotkey_problems: () => options.hotkeyProblems ?? [],
      effective_hotkeys: () => (options.failSettings ? {} : HOTKEYS),
      get_settings: () => {
        if (options.failSettings) throw "no settings";
        return testSettings({
          saveFolder: "/shots",
          hotkeys: HOTKEYS,
          ai: { ...DEFAULT_AI_PREFERENCES, ...options.ai },
          showInDock: options.showInDock ?? false,
        });
      },
      open_target: () => {
        if (options.failOpen) throw options.failOpen;
        return null;
      },
      printscreen_conflict: () => options.printScreen?.on ?? false,
      printscreen_fix: () => {
        const printScreen = options.printScreen;
        if (!printScreen) return false;
        if (printScreen.failFix) throw printScreen.failFix;
        printScreen.on = printScreen.staysOn ?? false;
        return printScreen.on;
      },
      printscreen_open_settings: () => null,
    },
    {
      shouldMockEvents: true,
      otherwise: (cmd) => {
        const why = options.fail?.[cmd];
        if (why) throw why;
        return null;
      },
    },
  );
}

const commands = (calls: CommandCall[]) => calls.map((call) => call.cmd);

describe("WelcomeWindow", () => {
  it("lists what each hotkey does with the user's own keys", async () => {
    mockBackend();
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: "Welcome to Grab-it" })).toBeInTheDocument();

    const text = (await screen.findByLabelText("Shift+PrintScreen")).closest("li") as HTMLElement;
    expect(within(text).getByText("Capture text")).toBeInTheDocument();
    const colour = screen.getByLabelText("Ctrl+Shift+PrintScreen");
    expect(within(colour).getAllByText(/Ctrl|Shift|PrintScreen/)).toHaveLength(3);
    const library = screen.getByLabelText("Alt+Shift+PrintScreen").closest("li") as HTMLElement;
    expect(within(library).getByText("Open the library")).toBeInTheDocument();
    const allInOne = screen.getByLabelText("Ctrl+Alt+PrintScreen").closest("li") as HTMLElement;
    expect(within(allInOne).getByText("Capture & record…")).toBeInTheDocument();
  });

  it.each([
    ["menu bar", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)"],
    ["system tray", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"],
    ["system tray", "Mozilla/5.0 (X11; Linux x86_64)"],
  ])("says the icon is in the %s on %s", async (place, userAgent) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
    mockBackend();
    render(<WelcomeWindow />);
    expect(await screen.findByText(new RegExp(`Click the Grab-it icon in the ${place}, or use a hotkey`))).toBeInTheDocument();
  });

  it("says AI agents need no provider", async () => {
    mockBackend();
    render(<WelcomeWindow />);
    expect(await screen.findByText(/AI agents can take screenshots without a provider/)).toBeInTheDocument();
  });

  it("says which hotkeys the desktop kept, once it has answered", async () => {
    const options = { hotkeyProblems: [] as string[] };
    mockBackend(options);
    render(<WelcomeWindow />);
    await screen.findByRole("heading", { name: "Welcome to Grab-it" });
    expect(screen.queryByRole("status", { name: "Hotkeys that are not working" })).not.toBeInTheDocument();

    options.hotkeyProblems = ["GNOME uses PrintScreen itself, so those keys do not reach Grab-it."];
    await act(() => emit("effective-hotkeys-changed", { screen: "Ctrl+Print" }));
    expect(await screen.findByRole("status", { name: "Hotkeys that are not working" })).toHaveTextContent(
      "GNOME uses PrintScreen itself",
    );
  });

  it("starts Scrolling capture from its row, which has no hotkey by default", async () => {
    const calls = mockBackend();
    render(<WelcomeWindow />);
    const row = (await screen.findByText("Scrolling capture")).closest("li") as HTMLElement;
    expect(row).toHaveTextContent("Grab-it scrolls down from what's on screen");
    expect(within(row).getByText("No hotkey")).toBeInTheDocument();
    expect(row.querySelector("kbd")).toBeNull();
    await userEvent.click(within(row).getByRole("button", { name: "Start Scrolling capture" }));
    expect(calls.filter((call) => call.cmd === "hub_capture").map((call) => (call.payload as { kind: string }).kind)).toEqual(["scroll"]);
  });

  it.each<[string, Partial<AiPreferences>]>([
    ["AI is off", { enabled: false, provider: "claudeCode" }],
    ["the provider describes nothing", { enabled: true, provider: "claudeCode", automaticDescriptions: false }],
    ["an endpoint describes captures", { enabled: true, provider: null }],
  ])("says AI is optional while %s, until Claude Code describes captures", async (_, ai) => {
    const options = { ai };
    mockBackend(options);
    render(<WelcomeWindow />);
    await screen.findByLabelText("Shift+PrintScreen");
    expect(screen.queryByText(/Claude Code describes/)).not.toBeInTheDocument();
    expect(screen.getByText(/Optional and off until you choose a provider in Settings/)).toBeInTheDocument();

    options.ai = { enabled: true, provider: "claudeCode" };
    await act(async () => {
      for (const listener of aiEvents.listeners) listener();
    });
    expect(await screen.findByText(/Claude Code describes each new capture/)).toBeInTheDocument();
    expect(screen.queryByText(/Optional and off/)).not.toBeInTheDocument();
  });

  describe("the Dock line", () => {
    const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
    const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)";
    const DOCK_LINE = /turn on Show Grab-it in the Dock in Settings/;

    it("says where to add a Dock icon on a Mac without one", async () => {
      vi.spyOn(navigator, "userAgent", "get").mockReturnValue(MAC);
      mockBackend({ showInDock: false });
      render(<WelcomeWindow />);
      expect(await screen.findByText(DOCK_LINE)).toBeInTheDocument();
    });

    it.each([
      ["a Mac with the Dock icon on", MAC, true],
      ["off macOS", LINUX, false],
    ])("is hidden on %s", async (_name, userAgent, showInDock) => {
      vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
      const calls = mockBackend({ showInDock });
      render(<WelcomeWindow />);
      await screen.findByLabelText("Shift+PrintScreen");
      await waitFor(() => expect(commands(calls)).toContain("get_settings"));
      expect(screen.queryByText(DOCK_LINE)).not.toBeInTheDocument();
    });
  });

  it("still explains itself when the hotkeys cannot be read", async () => {
    const calls = mockBackend({ failSettings: true });
    render(<WelcomeWindow />);
    await waitFor(() => expect(commands(calls)).toContain("get_settings"));
    expect(await screen.findByText("Capture a region")).toBeInTheDocument();
    expect(screen.getByText("Quick Access")).toBeInTheDocument();
  });

  it.each([
    ["Open Settings", "settings"],
    ["Open the Library", "library"],
  ])("%s opens %s", async (name, target) => {
    const calls = mockBackend();
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name }));
    await waitFor(() => expect(calls).toContainEqual({ cmd: "open_target", payload: { target } }));
  });

  it("starts a region capture the way the Library does, so that its window is hidden first", async () => {
    const calls = mockBackend();
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Capture a region now" }));
    await waitFor(() =>
      expect(calls).toContainEqual({
        cmd: "hub_capture",
        payload: { kind: "region", delaySeconds: null, monitor: null },
      }),
    );
    expect(commands(calls)).not.toContain("open_target");
  });

  it("says so when something cannot be opened", async () => {
    mockBackend({ failOpen: "could not open Settings" });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Open Settings" }));
    expect(await screen.findByText("could not open Settings")).toBeInTheDocument();
  });
});

describe("WelcomeWindow's PrintScreen notice", () => {
  const NOTICE = "PrintScreen also opens Windows' screen capture";

  it("stays hidden without a conflict, as off Windows", async () => {
    const calls = mockBackend();
    render(<WelcomeWindow />);
    await screen.findByRole("heading", { name: "Welcome to Grab-it" });
    await waitFor(() => expect(commands(calls)).toContain("printscreen_conflict"));
    expect(screen.queryByRole("heading", { name: NOTICE })).not.toBeInTheDocument();
  });

  it("turns Windows' setting off and goes away", async () => {
    const calls = mockBackend({ printScreen: { on: true } });
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: NOTICE })).toBeInTheDocument();
    expect(screen.getByText(/choose another hotkey instead of PrintScreen in Settings\./)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Use PrintScreen for Grab-it" }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: NOTICE })).not.toBeInTheDocument());
    expect(commands(calls)).toContain("printscreen_fix");
  });

  it("says so when Windows still has the setting on", async () => {
    mockBackend({ printScreen: { on: true, staysOn: true } });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Use PrintScreen for Grab-it" }));
    expect(await screen.findByText(/Windows still has the setting on/)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: NOTICE })).toBeInTheDocument();
  });

  it("shows why the setting could not be changed", async () => {
    mockBackend({ printScreen: { on: true, failFix: "Could not change the Windows setting (error 5)." } });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Use PrintScreen for Grab-it" }));
    expect(await screen.findByText("Could not change the Windows setting (error 5).")).toBeInTheDocument();
  });

  it("opens Windows settings and checks again on coming back", async () => {
    const calls = mockBackend({ printScreen: { on: true } });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Open Windows settings" }));
    await waitFor(() => expect(commands(calls)).toContain("printscreen_open_settings"));
    const checks = () => calls.filter((call) => call.cmd === "printscreen_conflict");
    expect(checks()).toHaveLength(1);
    fireEvent.focus(window);
    await waitFor(() => expect(checks()).toHaveLength(2));
    expect(screen.getByRole("heading", { name: NOTICE })).toBeInTheDocument();
  });

  it("can be dismissed", async () => {
    mockBackend({ printScreen: { on: true } });
    render(<WelcomeWindow />);
    await screen.findByRole("heading", { name: NOTICE });
    await userEvent.click(screen.getByRole("button", { name: "Dismiss PrintScreen notice" }));
    expect(screen.queryByRole("heading", { name: NOTICE })).not.toBeInTheDocument();
  });
});

function row(title: string): HTMLElement {
  return screen.getByText(title).closest("li") as HTMLElement;
}

describe("WelcomeWindow's Permissions page", () => {
  it("opens on the hotkeys when everything is allowed, as off macOS", async () => {
    const calls = mockBackend({ permissions: ALL_ALLOWED });
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: "Welcome to Grab-it" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Set up Grab-it" })).not.toBeInTheDocument();
    expect(commands(calls)).not.toContain("permission_finish");
  });

  it("opens on the hotkeys when the status cannot be read", async () => {
    mockBackend({ failPermissions: true });
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: "Welcome to Grab-it" })).toBeInTheDocument();
  });

  it("opens on the hotkeys when nothing is missing, and finishes a setup waiting for that", async () => {
    const calls = mockBackend({ permissions: { ...ALL_ALLOWED, inputMonitoring: "off", camera: "off", resume: true } });
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: "Welcome to Grab-it" })).toBeInTheDocument();
    await waitFor(() => expect(commands(calls)).toContain("permission_finish"));
    expect(commands(calls)).toContain("permission_prime_capture");
  });

  it("makes no throwaway capture unless setup resumes with nothing missing", async () => {
    for (const permissions of [ALL_ALLOWED, NOTHING_ASKED, WAITING_FOR_RESTART]) {
      const calls = mockBackend({ permissions });
      const view = render(<WelcomeWindow />);
      await screen.findByRole("heading", { name: /Welcome to Grab-it|Set up Grab-it/ });
      expect(commands(calls)).not.toContain("permission_prime_capture");
      view.unmount();
    }
  });

  it("lists every permission as not asked yet before Allow all", async () => {
    mockBackend({ permissions: NOTHING_ASKED });
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: "Set up Grab-it" })).toBeInTheDocument();
    for (const title of ["Screen Recording", "Input Monitoring", "Microphone", "Camera"]) {
      expect(within(row(title)).getByText("Not asked yet")).toBeInTheDocument();
    }
    expect(within(row("Screen Recording")).getByText(/Required/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Allow all" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Skip for now" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Restart Grab-it" })).not.toBeInTheDocument();
    expect(screen.queryByText(/private window picker/)).not.toBeInTheDocument();
  });

  it("opens while only Screen Recording is off", async () => {
    mockBackend({ permissions: { ...ALL_ALLOWED, screenRecording: "off" } });
    render(<WelcomeWindow />);
    expect(await screen.findByRole("heading", { name: "Set up Grab-it" })).toBeInTheDocument();
    expect(within(row("Screen Recording")).getByText("Off")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Continue" })).toBeInTheDocument();
  });

  it("asks for everything, then offers one restart while Screen Recording and Input Monitoring wait for it", async () => {
    const calls = mockBackend({ permissions: { ...NOTHING_ASKED }, afterAllowAll: WAITING_FOR_RESTART });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Allow all" }));

    const restart = await screen.findByRole("button", { name: "Restart Grab-it" });
    expect(commands(calls)).toContain("permission_request_all");
    for (const title of ["Screen Recording", "Input Monitoring"]) {
      expect(within(row(title)).getByText("Turn on in System Settings")).toBeInTheDocument();
    }
    for (const title of ["Microphone", "Camera"]) {
      expect(within(row(title)).getByText("Allowed")).toBeInTheDocument();
    }
    expect(screen.getByText(/only lets Grab-it use them after a restart/)).toBeInTheDocument();
    expect(screen.getByText(/may ask to let Grab-it bypass the system private window picker/)).toBeInTheDocument();
    expect(screen.getByText(/Allow For One Month: macOS asks again about once a month/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Allow all" })).not.toBeInTheDocument();

    await userEvent.click(within(row("Input Monitoring")).getByRole("button", { name: /Open System Settings for/ }));
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: "permission_open_settings", payload: { permission: "inputMonitoring" } }),
    );

    await userEvent.click(restart);
    await waitFor(() => expect(commands(calls)).toContain("permission_restart"));
    expect(commands(calls)).not.toContain("permission_finish");
  });

  it("still offers Restart Grab-it when reopened after Allow all", async () => {
    const calls = mockBackend({
      permissions: { ...NOTHING_ASKED },
      afterAllowAll: { ...WAITING_FOR_RESTART, askedThisLaunch: true },
    });
    const first = render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Allow all" }));
    await screen.findByRole("button", { name: "Restart Grab-it" });
    first.unmount();

    render(<WelcomeWindow />);
    const restart = await screen.findByRole("button", { name: "Restart Grab-it" });
    expect(within(row("Screen Recording")).getByText("Turn on in System Settings")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Continue" })).not.toBeInTheDocument();
    await userEvent.click(restart);
    await waitFor(() => expect(commands(calls)).toContain("permission_restart"));
    expect(commands(calls)).not.toContain("permission_finish");
  });

  it("offers Continue once Allow all leaves nothing waiting for a restart", async () => {
    const calls = mockBackend({
      permissions: { ...NOTHING_ASKED },
      afterAllowAll: { ...ALL_ALLOWED, microphone: "off", resume: true },
    });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Allow all" }));

    await userEvent.click(await screen.findByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("heading", { name: "Welcome to Grab-it" })).toBeInTheDocument();
    expect(commands(calls)).toContain("permission_finish");
  });

  it("shows a declined permission as off with a way to System Settings", async () => {
    const calls = mockBackend({ permissions: { ...ALL_ALLOWED, screenRecording: "off", camera: "off" } });
    render(<WelcomeWindow />);
    await screen.findByRole("heading", { name: "Set up Grab-it" });
    expect(within(row("Microphone")).getByText("Allowed")).toBeInTheDocument();
    expect(within(row("Camera")).getByText("Off")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Skip for now" })).not.toBeInTheDocument();

    await userEvent.click(within(row("Camera")).getByRole("button", { name: "Open System Settings for Camera" }));
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: "permission_open_settings", payload: { permission: "camera" } }),
    );
    expect(screen.getByRole("button", { name: "Continue" })).toBeInTheDocument();

    await userEvent.click(
      within(row("Screen Recording")).getByRole("button", { name: "Open System Settings for Screen Recording" }),
    );
    expect(await screen.findByRole("button", { name: "Restart Grab-it" })).toBeInTheDocument();
  });

  it.each([
    ["finishes setup", {}],
    ["still goes on when that cannot be saved", { permission_finish: "disk full" }],
  ])("Skip for now goes to the hotkeys and %s", async (_, fail) => {
    const calls = mockBackend({ permissions: NOTHING_ASKED, fail });
    render(<WelcomeWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Skip for now" }));
    expect(await screen.findByRole("heading", { name: "Welcome to Grab-it" })).toBeInTheDocument();
    expect(commands(calls)).toContain("permission_finish");
    expect(commands(calls)).not.toContain("permission_request_all");
  });

  describe("while it is open", () => {
    fakeTimersInEachTest();

    it("follows answers as they arrive by polling the status", async () => {
      const options = { permissions: { ...NOTHING_ASKED } as PermissionStatus };
      mockBackend(options);
      render(<WelcomeWindow />);
      await screen.findByRole("heading", { name: "Set up Grab-it" });

      options.permissions = { ...NOTHING_ASKED, microphone: "allowed" };
      expect(within(row("Microphone")).queryByText("Allowed")).not.toBeInTheDocument();
      await pass(POLL_MS);
      expect(within(row("Microphone")).getByText("Allowed")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Allow all" })).toBeInTheDocument();

      options.permissions = { ...WAITING_FOR_RESTART, askedThisLaunch: true };
      await pass(POLL_MS);
      expect(screen.getByRole("button", { name: "Restart Grab-it" })).toBeInTheDocument();
    });
  });

  it.each([
    ["ask macOS for them", "permission_request_all", NOTHING_ASKED, ["Allow all"]],
    ["open System Settings", "permission_open_settings", WAITING_FOR_RESTART, ["Open System Settings for Camera"]],
    ["restart", "permission_restart", WAITING_FOR_RESTART, ["Open System Settings for Screen Recording", "Restart Grab-it"]],
  ])("says why Grab-it cannot %s", async (_, command, permissions, buttons) => {
    mockBackend({ permissions: { ...permissions, camera: "off" }, fail: { [command]: "macOS said no" } });
    render(<WelcomeWindow />);
    for (const name of buttons) await userEvent.click(await screen.findByRole("button", { name }));
    expect(await screen.findByText("macOS said no")).toHaveAttribute("role", "status");
    expect(screen.getByRole("heading", { name: "Set up Grab-it" })).toBeInTheDocument();
  });
});
