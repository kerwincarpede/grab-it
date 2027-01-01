import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { mockWindows } from "@tauri-apps/api/mocks";
import { beforeEach, describe, expect, it } from "vitest";
import PinWindow from "./PinWindow";
import { clampOpacity, imageLimit, MIN_OPACITY, wheelFactor, wheelOpacity, ZOOM_STEP, type PinSize } from "./api";
import { fakeTimersInEachTest, pass } from "../test/fakeTimers";
import { mockCommands, type CommandCall, type CommandName } from "../test/mockCommands";

fakeTimersInEachTest();
let user: UserEvent;
beforeEach(() => {
  user = userEvent.setup({ delay: null });
});

const SHOWN: PinSize = { width: 40, height: 40, windowWidth: 240, windowHeight: 96 };

interface Backend {
  calls: CommandCall[];
}

function mockBackend({
  editable = true,
  warnCovered = false,
  canFade = true,
  failing,
}: { editable?: boolean; warnCovered?: boolean; canFade?: boolean; failing?: CommandName } = {}): Backend {
  const answer = <T,>(cmd: CommandName, value: T) => () => {
    if (cmd === failing) throw `${cmd} failed`;
    return value;
  };
  const calls = mockCommands(
    {
      pin_info: answer("pin_info", { width: 900, height: 520, editable, warnCovered, canFade, shown: SHOWN }),
      pin_image: answer("pin_image", new ArrayBuffer(4)),
      pin_zoom: answer("pin_zoom", { ...SHOWN, width: 44, height: 44 }),
      pin_lock: answer("pin_lock", null),
      pin_nudge: answer("pin_nudge", null),
      pin_copy: answer("pin_copy", null),
      pin_edit: answer("pin_edit", null),
      pin_close: answer("pin_close", null),
    },
    { otherwise: () => null },
  );
  return { calls };
}

const commands = (backend: Backend) =>
  backend.calls.map((call) => call.cmd).filter((cmd) => cmd !== "pin_info" && cmd !== "pin_image");

describe("PinWindow", () => {
  it("shows a tiny capture at its own size, in a window with room for the toolbar", async () => {
    const view = { width: window.innerWidth, height: window.innerHeight };
    try {
      window.innerWidth = SHOWN.windowWidth;
      window.innerHeight = SHOWN.windowHeight;
      URL.createObjectURL = () => "blob:pin";
      URL.revokeObjectURL = () => undefined;
      mockBackend();
      render(<PinWindow />);
      const image = await screen.findByAltText("Pinned capture");
      await waitFor(() => expect(image).toHaveStyle({ maxWidth: "40px", maxHeight: "40px" }));
      await user.click(screen.getByRole("button", { name: "Larger" }));
      await waitFor(() => expect(image).toHaveStyle({ maxWidth: "44px", maxHeight: "44px" }));
      window.innerWidth = 500;
      fireEvent(window, new Event("resize"));
      expect(image.style.maxWidth).toBe("");
    } finally {
      window.innerWidth = view.width;
      window.innerHeight = view.height;
    }
  });

  it("lets the image fill a window that was made larger by hand", () => {
    expect(imageLimit(SHOWN, { width: 240, height: 96 })).toEqual({ maxWidth: 40, maxHeight: 40 });
    expect(imageLimit(SHOWN, { width: 240, height: 200 })).toEqual({});
  });

  it("opens a capture in the editor from Annotate", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    await user.click(await screen.findByRole("button", { name: "Annotate" }));
    expect(commands(backend)).toEqual(["pin_edit"]);
  });

  it("hides Annotate for an image pinned from the editor", async () => {
    const backend = mockBackend({ editable: false });
    render(<PinWindow />);
    await waitFor(() => expect(backend.calls.map((call) => call.cmd)).toContain("pin_info"));
    await pass(0);
    expect(screen.getByRole("button", { name: "Copy" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Annotate" })).not.toBeInTheDocument();
  });

  it("copies from its button and with Ctrl+C, and says so for a moment", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    await user.click(screen.getByRole("button", { name: "Copy" }));
    expect(await screen.findByRole("status")).toHaveTextContent("Copied");
    await pass(1600);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    expect(await screen.findByRole("status")).toHaveTextContent("Copied");
    fireEvent.keyDown(window, { key: "с", code: "KeyC", ctrlKey: true });
    expect(commands(backend)).toEqual(["pin_copy", "pin_copy", "pin_copy"]);
  });

  it.each([
    ["Copy", "pin_copy"],
    ["Larger", "pin_zoom"],
    ["Lock", "pin_lock"],
    ["Annotate", "pin_edit"],
  ] as const)("says why %s failed", async (name, failing) => {
    mockBackend({ failing });
    render(<PinWindow />);
    await user.click(await screen.findByRole("button", { name }));
    expect(await screen.findByRole("status")).toHaveTextContent(`${failing} failed`);
  });

  it("says for a while that other windows can cover it, where the desktop decides that", async () => {
    mockBackend({ warnCovered: true });
    render(<PinWindow />);
    expect(await screen.findByRole("status")).toHaveTextContent("Other windows can cover this pin.");
    await pass(1600);
    expect(screen.getByRole("status")).toBeInTheDocument();
    await pass(8000);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("says why the pinned image could not be read", async () => {
    mockBackend({ failing: "pin_image" });
    render(<PinWindow />);
    expect(await screen.findByRole("status")).toHaveTextContent("pin_image failed");
  });

  it("resizes with the buttons, the keyboard and the wheel", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    await user.click(screen.getByRole("button", { name: "Larger" }));
    await user.click(screen.getByRole("button", { name: "Smaller" }));
    fireEvent.keyDown(window, { key: "+" });
    fireEvent.keyDown(window, { key: "-" });
    fireEvent.wheel(window, { deltaY: -120, clientX: 30, clientY: 40 });

    const factors = backend.calls
      .filter((call) => call.cmd === "pin_zoom")
      .map((call) => (call.payload as { factor: number }).factor);
    expect(factors).toEqual([ZOOM_STEP, 1 / ZOOM_STEP, ZOOM_STEP, 1 / ZOOM_STEP, ZOOM_STEP]);
    const around = backend.calls
      .filter((call) => call.cmd === "pin_zoom")
      .map((call) => (call.payload as { around: { x: number; y: number } }).around);
    const corner = { x: window.innerWidth, y: 0 };
    const middle = { x: window.innerWidth / 2, y: window.innerHeight / 2 };
    expect(around).toEqual([corner, corner, middle, middle, { x: 30, y: 40 }]);
  });

  it("stays solid where the desktop cannot draw see-through windows", async () => {
    mockBackend({ canFade: false });
    render(<PinWindow />);
    await screen.findByRole("button", { name: "Annotate" });
    expect(screen.queryByRole("slider", { name: "Opacity" })).toBeNull();
    fireEvent.wheel(window, { deltaY: 120, ctrlKey: true });
    expect(screen.getByTestId("pin").style.getPropertyValue("--pin-opacity")).toBe("1");
  });

  it("fades with the slider and Ctrl/⌘ + wheel, leaving plain wheel to resize", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    const slider = await screen.findByRole("slider", { name: "Opacity" });
    const pin = screen.getByTestId("pin");
    expect(slider).toHaveValue("100");
    expect(pin.style.getPropertyValue("--pin-opacity")).toBe("1");

    fireEvent.change(slider, { target: { value: "50" } });
    expect(slider).toHaveValue("50");
    expect(pin.style.getPropertyValue("--pin-opacity")).toBe("0.5");

    fireEvent.wheel(window, { deltaY: 120, ctrlKey: true });
    expect(slider).toHaveValue("40");
    fireEvent.wheel(window, { deltaY: -120, metaKey: true });
    fireEvent.wheel(window, { deltaY: -120, metaKey: true });
    expect(slider).toHaveValue("60");
    expect(pin.style.getPropertyValue("--pin-opacity")).toBe("0.6");
    expect(commands(backend)).toEqual([]);

    for (let i = 0; i < 10; i++) fireEvent.wheel(window, { deltaY: 120, ctrlKey: true });
    expect(slider).toHaveValue(String(MIN_OPACITY * 100));

    fireEvent.wheel(window, { deltaY: -120 });
    await waitFor(() => expect(commands(backend)).toEqual(["pin_zoom"]));
  });

  it("locks the pin and says how to unlock it", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    await user.click(await screen.findByRole("button", { name: "Lock" }));
    expect(await screen.findByRole("status")).toHaveTextContent("tray menu");
    expect(commands(backend)).toEqual(["pin_lock"]);
  });

  it("nudges with the arrow keys, 1px or 10px with Shift", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    await screen.findByRole("button", { name: "Lock" });

    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "ArrowUp" });
    fireEvent.keyDown(window, { key: "ArrowLeft", shiftKey: true });
    fireEvent.keyDown(window, { key: "ArrowDown", shiftKey: true });

    await waitFor(() => expect(commands(backend)).toHaveLength(4));
    const moves = backend.calls.filter((call) => call.cmd === "pin_nudge").map((call) => call.payload);
    expect(moves).toEqual([
      { dx: 1, dy: 0 },
      { dx: 0, dy: -1 },
      { dx: -10, dy: 0 },
      { dx: 0, dy: 10 },
    ]);
  });

  it("leaves the arrow keys to the opacity slider while it has focus", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    const slider = await screen.findByRole("slider", { name: "Opacity" });
    fireEvent.keyDown(slider, { key: "ArrowLeft" });
    expect(commands(backend)).not.toContain("pin_nudge");
  });

  it.each<[string, () => void]>([
    ["Escape", () => fireEvent.keyDown(window, { key: "Escape" })],
    ["a double-click", () => fireEvent.doubleClick(screen.getByTestId("pin"))],
    ["Close", () => fireEvent.click(screen.getByRole("button", { name: "Close" }))],
  ])("closes once with %s", async (_with, close) => {
    const backend = mockBackend();
    render(<PinWindow />);
    close();
    close();
    await pass(0);
    expect(commands(backend)).toEqual(["pin_close"]);
  });

  it("can be closed again when closing failed", async () => {
    const backend = mockBackend({ failing: "pin_close" });
    render(<PinWindow />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByRole("status")).toHaveTextContent("pin_close failed");
    fireEvent.keyDown(window, { key: "Escape" });
    await pass(0);
    expect(commands(backend)).toEqual(["pin_close", "pin_close"]);
  });

  it("drags the window from the image, but not from the bar or on a second press", async () => {
    const backend = mockBackend();
    mockWindows("pin");
    render(<PinWindow />);
    const pin = screen.getByTestId("pin");
    fireEvent.mouseDown(pin, { button: 0, detail: 2 });
    fireEvent.mouseDown(pin, { button: 2, detail: 1 });
    fireEvent.mouseDown(screen.getByRole("toolbar"), { button: 0, detail: 1 });
    expect(commands(backend)).toEqual([]);
    fireEvent.mouseDown(pin, { button: 0, detail: 1 });
    expect(commands(backend)).toEqual(["plugin:window|start_dragging"]);
  });

  it("does not close when a toolbar button is double-clicked", async () => {
    const backend = mockBackend();
    render(<PinWindow />);
    fireEvent.doubleClick(await screen.findByRole("button", { name: "Larger" }));
    expect(commands(backend)).not.toContain("pin_close");
  });
});

describe("wheelFactor", () => {
  it("grows on scroll up and shrinks on scroll down", () => {
    expect(wheelFactor(-100)).toBe(ZOOM_STEP);
    expect(wheelFactor(100)).toBe(1 / ZOOM_STEP);
    expect(wheelFactor(0)).toBeNull();
  });
});

describe("opacity", () => {
  it("steps by 10% and stays between the minimum and fully solid", () => {
    expect(wheelOpacity(1, 100)).toBe(0.9);
    expect(wheelOpacity(0.9, -100)).toBe(1);
    expect(wheelOpacity(1, -100)).toBe(1);
    expect(wheelOpacity(MIN_OPACITY, 100)).toBe(MIN_OPACITY);
    expect(wheelOpacity(0.5, 0)).toBe(0.5);
    expect(clampOpacity(0.33)).toBe(0.3);
    expect(clampOpacity(0)).toBe(MIN_OPACITY);
    expect(clampOpacity(Number.NaN)).toBe(1);
  });
});
