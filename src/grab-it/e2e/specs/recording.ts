import path from "node:path";
import { $, browser, expect } from "@wdio/globals";
import {
  clickElement,
  drag,
  LIVE_OVERLAY,
  markByText,
  startRegionCapture,
  switchToMainWindow,
  switchToPage,
  waitForCapture,
} from "../support/app";
import { currentSandbox, RECORDING_FIXTURE } from "../support/sandbox";

const EDITOR_READY = '[data-testid="editor"][data-ready="true"]';

async function showsPicture(selector: string): Promise<boolean> {
  return browser.execute((wanted: string) => {
    const image = document.querySelector<HTMLImageElement>(wanted);
    return image !== null && image.complete && image.naturalWidth > 0;
  }, selector);
}

async function captureOverPicture(): Promise<void> {
  await startRegionCapture();
  await switchToPage("overlay", LIVE_OVERLAY);
  await browser.waitUntil(() => showsPicture(`${LIVE_OVERLAY} img.overlay-image`), {
    timeoutMsg: "The capture overlay has no picture",
  });
  await drag({ x: 200, y: 200 }, { x: 500, y: 400 });
}

describe("Video editor", () => {
  const sandbox = currentSandbox();

  it("opens a recording from the Library", async () => {
    await switchToMainWindow();
    await clickElement(`button.tile-main[aria-label="${RECORDING_FIXTURE}"]`);
    await clickElement('aside.details button[aria-label="Open in the recording editor"]');
    await switchToPage("recording", ".recording-editor");
    await markByText("body", RECORDING_FIXTURE);
  });

  it("leaves the pictures in the windows opened after it", async () => {
    await captureOverPicture();
    await waitForCapture(sandbox, 1);
    await captureOverPicture();
    const capture = await waitForCapture(sandbox, 2);

    await switchToPage("quick", `button[aria-label="Annotate ${path.basename(capture)}"]`);
    await clickElement('button[title="Open in the editor"]');
    await switchToPage("editor", EDITOR_READY);
    await expect($(".editor-canvas canvas")).toExist();
  });
});
