import { act, fireEvent, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useReleased } from "./useReleased";

async function waitingOn() {
  const { result } = renderHook(() => useReleased());
  return async (begin: () => void) => {
    begin();
    const done = vi.fn();
    void result.current().then(done);
    await act(async () => {});
    return done;
  };
}
const settled = () => act(async () => {});

describe("useReleased", () => {
  beforeEach(() => void (document.body.innerHTML = '<input type="range" /><input id="text" />'));
  const slider = () => document.querySelector("input") as HTMLInputElement;

  it("is ready at once when nothing is held", async () => {
    const wait = await waitingOn();
    expect(await wait(() => fireEvent.keyDown(document.querySelector("#text")!, { code: "KeyA" }))).toHaveBeenCalled();
  });

  it("waits for a drag through a loss of window focus, until the pointer is let go", async () => {
    const wait = await waitingOn();
    const done = await wait(() => fireEvent.pointerDown(document.body, { pointerId: 1 }));
    fireEvent.blur(window);
    fireEvent.pointerMove(document.body, { pointerId: 1, buttons: 1 });
    await settled();
    expect(done).not.toHaveBeenCalled();
    fireEvent.pointerUp(document.body, { pointerId: 1 });
    await settled();
    expect(done).toHaveBeenCalled();
  });

  it("notices a pointer let go outside the window when it comes back", async () => {
    const wait = await waitingOn();
    const done = await wait(() => fireEvent.pointerDown(document.body, { pointerId: 1 }));
    fireEvent.pointerMove(document.body, { pointerId: 1, buttons: 0 });
    await settled();
    expect(done).toHaveBeenCalled();
  });

  it.each([
    ["the key is let go", () => fireEvent.keyUp(slider(), { code: "ArrowRight" })],
    ["the slider loses focus", () => fireEvent.focusOut(slider())],
    ["the window loses focus", () => fireEvent.blur(window)],
  ])("waits for a key held on a slider until %s", async (_, letGo) => {
    const wait = await waitingOn();
    const done = await wait(() => fireEvent.keyDown(slider(), { code: "ArrowRight" }));
    expect(done).not.toHaveBeenCalled();
    letGo();
    await settled();
    expect(done).toHaveBeenCalled();
  });
});
