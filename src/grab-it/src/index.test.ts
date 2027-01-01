import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";
import page from "../index.html?raw";

const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)";
const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0";

function firstBackground(hash: string, userAgent: string): string {
  const style = { background: "" };
  const script = /<script>([\s\S]*?)<\/script>/.exec(page)?.[1] ?? "";
  runInNewContext(script, { location: { hash }, navigator: { userAgent }, document: { documentElement: { style } } });
  return style.background;
}

describe("the page before its styles load", () => {
  it.each(["#/recordframe?shape=region&margin=6&protected=0", "#/recordbar", "#/webcam?shape=circle"])("is see-through on Linux for %s", (hash) => {
    expect(firstBackground(hash, LINUX)).toBe("transparent");
    expect(firstBackground(hash, MAC)).toBe("");
    expect(firstBackground(hash, WINDOWS)).toBe("");
  });

  it.each(["#/recordframe?shape=region&margin=6&protected=0&solid=1", "#/recordbar?solid=1", "#/library", "#/webcams", ""])("keeps its own background on Linux for %j", (hash) => {
    expect(firstBackground(hash, LINUX)).toBe("");
  });

  it("is dark for the video editor", () => {
    expect(firstBackground("#/recording", LINUX)).toBe("#16181d");
  });
});
