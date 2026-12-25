import { expect, it } from "vitest";
import { DETAILS_WIDTH, clampDetailsWidth } from "./detailsWidth";

it("keeps the details between their minimum and maximum, leaving the grid room", () => {
  expect(clampDetailsWidth(100)).toBe(DETAILS_WIDTH.min);
  expect(clampDetailsWidth(5000)).toBe(DETAILS_WIDTH.max);
  expect(clampDetailsWidth(450.4)).toBe(450);
  expect(clampDetailsWidth(600, 900)).toBe(540);
  expect(clampDetailsWidth(600, 500)).toBe(DETAILS_WIDTH.min);
});
