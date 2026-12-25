import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { $, browser } from "@wdio/globals";
import { PNG } from "pngjs";
import type { Sandbox } from "./sandbox";

export interface Point {
  x: number;
  y: number;
}

interface PageState {
  hash: string;
  has: boolean;
}

export async function switchToPage(route: string, selector?: string, timeout = 30_000): Promise<string> {
  let found: string | undefined;
  await browser.waitUntil(
    async () => {
      for (const handle of await browser.getWindowHandles()) {
        try {
          await browser.switchToWindow(handle);
          const page: PageState = await browser.execute(
            (wanted: string | null) => ({
              hash: location.hash,
              has: wanted === null || document.querySelector(wanted) !== null,
            }),
            selector ?? null,
          );
          const [shown] = page.hash.replace(/^#\/?/, "").split(/[?/]/);
          if (shown === route && page.has) {
            found = handle;
            return true;
          }
        } catch {
        }
      }
      return false;
    },
    { timeout, interval: 300, timeoutMsg: `No ${route} window${selector ? ` showing ${selector}` : ""} within ${timeout} ms` },
  );
  if (!found) throw new Error(`No ${route} window`);
  await browser.switchToWindow(found);
  return found;
}

export async function switchToMainWindow(): Promise<string> {
  const handle = await switchToPage("app", ".app-window");
  await browser.waitUntil(() => browser.execute(() => document.visibilityState === "visible"), {
    timeout: 30_000,
    timeoutMsg: "The Library never came back after the capture",
  });
  return handle;
}

export async function clickElement(selector: string): Promise<void> {
  const element = $(selector);
  await element.waitForClickable();
  await element.click();
}

export async function clickHidingElement(selector: string): Promise<void> {
  const element = $(selector);
  await element.waitForClickable();
  await browser.execute((wanted: string) => {
    document.querySelector<HTMLElement>(wanted)?.click();
  }, selector);
}

let marks = 0;

export async function markByText(selector: string, text: string, timeout = 20_000): Promise<string> {
  const mark = `e2e-${process.pid}-${++marks}`;
  await browser.waitUntil(
    () =>
      browser.execute(
        (wanted: string, words: string, id: string) => {
          const match = Array.from(document.querySelectorAll(wanted)).find((element) =>
            (element.textContent ?? "").replace(/\s+/g, " ").includes(words),
          );
          match?.setAttribute("data-e2e-mark", id);
          return match !== undefined;
        },
        selector,
        text,
        mark,
      ),
    { timeout, interval: 250, timeoutMsg: `Nothing matching ${selector} says "${text}"` },
  );
  return `[data-e2e-mark="${mark}"]`;
}

export async function clickText(selector: string, text: string): Promise<void> {
  await clickElement(await markByText(selector, text));
}

export async function startRegionCapture(): Promise<void> {
  await switchToMainWindow();
  await clickHidingElement("button.capture-main");
}

export async function startMenuCapture(title: "Capture screen" | "Capture & record…" | "Capture window"): Promise<void> {
  await switchToMainWindow();
  await browser.waitUntil(
    async () => {
      if (!(await $(".capture-menu").isExisting())) await clickElement("button.capture-more");
      return $(".capture-menu").isExisting();
    },
    { timeout: 20_000, interval: 500, timeoutMsg: "The New capture menu never opened" },
  );
  await clickHidingElement(await markByText('.capture-menu [role="menuitem"]', title));
}

export const LIVE_OVERLAY = '[data-testid="overlay"][data-ready="true"][data-shown="true"]';

export async function drag(from: Point, to: Point): Promise<void> {
  await browser
    .action("pointer", { parameters: { pointerType: "mouse" } })
    .move({ x: Math.round(from.x), y: Math.round(from.y) })
    .down({ button: 0 })
    .pause(50)
    .move({ x: Math.round((from.x + to.x) / 2), y: Math.round((from.y + to.y) / 2), duration: 150 })
    .move({ x: Math.round(to.x), y: Math.round(to.y), duration: 150 })
    .pause(50)
    .up({ button: 0 })
    .perform(true)
    .catch((err: unknown) => {
      if (!/no such window/i.test(String(err))) throw err;
    });
}

export async function dragRegionOnOverlay(from: Point, to: Point): Promise<void> {
  await switchToPage("overlay", LIVE_OVERLAY);
  await $(`${LIVE_OVERLAY} img.overlay-image`).waitForExist();
  await drag(from, to);
}

export async function boxOf(selector: string): Promise<{ x: number; y: number; width: number; height: number }> {
  await $(selector).waitForDisplayed();
  return browser.execute((wanted: string) => {
    const box = document.querySelector(wanted)?.getBoundingClientRect();
    return { x: box?.left ?? 0, y: box?.top ?? 0, width: box?.width ?? 0, height: box?.height ?? 0 };
  }, selector);
}

export function captures(sandbox: Sandbox): string[] {
  if (!fs.existsSync(sandbox.originals)) return [];
  return fs
    .readdirSync(sandbox.originals)
    .filter((name) => name.endsWith(".png"))
    .sort()
    .map((name) => path.join(sandbox.originals, name));
}

function isCompletePng(file: string): boolean {
  try {
    const bytes = fs.readFileSync(file);
    return (
      bytes.length > 20 &&
      bytes.subarray(0, 8).toString("hex") === "89504e470d0a1a0a" &&
      bytes.subarray(-12).toString("hex") === "0000000049454e44ae426082"
    );
  } catch {
    return false;
  }
}

function isJson(file: string): boolean {
  try {
    JSON.parse(fs.readFileSync(file, "utf8"));
    return true;
  } catch {
    return false;
  }
}

export async function waitForCapture(sandbox: Sandbox, count: number, timeout = 30_000): Promise<string> {
  let newest = "";
  await browser.waitUntil(
    async () => {
      const all = captures(sandbox);
      if (all.length < count) return false;
      newest = all[all.length - 1];
      return isJson(sidecar(newest, "meta.json")) && isCompletePng(newest);
    },
    {
      timeout,
      interval: 250,
      timeoutMsg: `Expected ${count} saved capture(s) in ${sandbox.originals}, found ${captures(sandbox).length}`,
    },
  );
  return newest;
}

export async function waitForText(selector: string, accept: (text: string) => boolean, timeout = 20_000): Promise<string> {
  let text = "";
  await browser.waitUntil(
    async () => {
      const read: string | null = await browser.execute(
        (wanted: string) => document.querySelector(wanted)?.textContent ?? null,
        selector,
      );
      if (read === null) return false;
      text = read.replace(/\s+/g, " ").trim();
      return accept(text);
    },
    { timeout, interval: 250, timeoutMsg: `${selector} never showed the expected text (last: "${text}")` },
  );
  return text;
}

export function sidecar(capture: string, suffix: "meta.json" | "annotations.json"): string {
  return capture.replace(/\.png$/, `.${suffix}`);
}

export async function waitForJson<T>(file: string, accept: (value: T) => boolean = () => true, timeout = 20_000): Promise<T> {
  let value: T | undefined;
  await browser.waitUntil(
    async () => {
      try {
        value = JSON.parse(fs.readFileSync(file, "utf8")) as T;
        return accept(value);
      } catch {
        return false;
      }
    },
    { timeout, interval: 250, timeoutMsg: `${file} never held what was expected` },
  );
  return value as T;
}

export function pngSize(file: string): { width: number; height: number } {
  const bytes = fs.readFileSync(file);
  if (bytes.subarray(0, 8).toString("hex") !== "89504e470d0a1a0a") throw new Error(`${file} is not a PNG`);
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
}

export type Rgb = [number, number, number];

export interface DecodedPng {
  width: number;
  height: number;
  at(x: number, y: number): Rgb;
}

export function readPng(file: string): DecodedPng {
  const png = PNG.sync.read(fs.readFileSync(file));
  return {
    width: png.width,
    height: png.height,
    at(x, y) {
      const px = Math.round(x);
      const py = Math.round(y);
      if (px < 0 || py < 0 || px >= png.width || py >= png.height) {
        throw new Error(`(${px}, ${py}) is outside ${file}, ${png.width}×${png.height}`);
      }
      const i = (py * png.width + px) * 4;
      return [png.data[i], png.data[i + 1], png.data[i + 2]];
    },
  };
}

export function closeTo(actual: Rgb, expected: Rgb, tolerance = 8): boolean {
  return actual.every((channel, i) => Math.abs(channel - expected[i]) <= tolerance);
}

export function sha256(file: string): string {
  return createHash("sha256").update(fs.readFileSync(file)).digest("hex");
}

export function answerSaveDialog(target: string): void {
  if (process.platform !== "linux") throw new Error("answerSaveDialog only drives GTK's dialog on Linux");
  const xdotool = (...args: string[]) => execFileSync("xdotool", args, { encoding: "utf8", timeout: 30_000 }).trim();
  const [dialog] = xdotool("search", "--sync", "--onlyvisible", "--name", "^Save File$").split(/\s+/);
  xdotool("windowfocus", "--sync", dialog);
  xdotool("key", "--clearmodifiers", "ctrl+a");
  xdotool("type", "--delay", "15", target);
  xdotool("key", "Return");
}
