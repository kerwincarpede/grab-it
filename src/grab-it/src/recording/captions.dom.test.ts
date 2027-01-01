import { afterEach, expect, it, vi } from "vitest";
import { cuePng, DEFAULT_CAPTION_STYLE } from "./captions";

afterEach(() => vi.restoreAllMocks());

it("paints a caption for the export inside the page, where the preview gets its font, and leaves nothing behind", async () => {
  const inPage: boolean[] = [];
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
    return {
      measureText: (text: string) => ({ width: text.length * 10 }),
      clearRect: () => undefined,
      fillRect: () => undefined,
      fillText: () => inPage.push(this.isConnected),
    } as unknown as null;
  });
  vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation((callback) => callback(new Blob([new Uint8Array([1, 2])])));
  const painted = await cuePng("Hello", DEFAULT_CAPTION_STYLE, 640, 360);
  expect(painted?.png).toEqual(new Uint8Array([1, 2]));
  expect(inPage).toEqual([true]);
  expect(document.querySelector("canvas")).toBeNull();
});
