import { fireEvent, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useEscape } from "./escape";

it("gives Esc to what was opened last, and to the page again once all are closed", () => {
  const page = vi.fn();
  const outer = vi.fn();
  const inner = vi.fn();
  window.addEventListener("keydown", page);
  const first = renderHook(({ active }) => useEscape(active, outer), { initialProps: { active: true } });
  const second = renderHook(({ active }) => useEscape(active, inner), { initialProps: { active: true } });

  fireEvent.keyDown(window, { key: "a" });
  fireEvent.keyDown(window, { key: "Escape" });
  expect(inner).toHaveBeenCalledTimes(1);
  second.rerender({ active: false });
  fireEvent.keyDown(window, { key: "Escape" });
  expect(outer).toHaveBeenCalledTimes(1);
  expect(page).toHaveBeenCalledTimes(1);

  first.unmount();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(page).toHaveBeenCalledTimes(2);
  expect(inner).toHaveBeenCalledTimes(1);
  window.removeEventListener("keydown", page);
});
