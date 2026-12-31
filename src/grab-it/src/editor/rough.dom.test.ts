import { afterEach, describe, expect, it, vi } from "vitest";
import type { CaptureImage } from "./cut";
import { averaged, roughCells } from "./rough";

describe("the stand-in for a blur", () => {
  afterEach(() => vi.restoreAllMocks());

  it("samples a copy shrunk to nearly the size of a cell, made once per capture", () => {
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ drawImage } as unknown as CanvasRenderingContext2D);
    const image = Object.assign(document.createElement("canvas"), { width: 1600, height: 1000 }) as CaptureImage;
    expect(averaged(image, 6)).toEqual({ source: image, shrink: 1 });
    expect(drawImage).not.toHaveBeenCalled();

    const { source, shrink } = averaged(image, 12);
    expect(shrink).toBe(8);
    expect([(source as HTMLCanvasElement).width, (source as HTMLCanvasElement).height]).toEqual([200, 125]);
    const made = drawImage.mock.calls.length;

    const cells = roughCells(image, { x: 80, y: 40, width: 120, height: 48 }, 12);
    expect([cells.width, cells.height]).toEqual([10, 4]);
    expect(drawImage.mock.calls.slice(made)).toEqual([[source, 10, 5, 15, 6, 0, 0, 10, 4]]);
    expect(averaged(image, 5000).shrink).toBe(256);
  });
});
