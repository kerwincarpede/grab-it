import fs from "node:fs";
import path from "node:path";

export const SANDBOX_VAR = "GRAB_IT_E2E_SANDBOX";

export const RECORDING_FIXTURE = "recording.mp4";

const IDENTIFIER = "com.kerwincarpede.grabit";

export function windowsAppDataFolders(): { roaming: string; local: string } {
  const roaming = process.env.APPDATA;
  const local = process.env.LOCALAPPDATA;
  if (!roaming || !local) throw new Error("APPDATA and LOCALAPPDATA must be set on Windows");
  return { roaming: path.join(roaming, IDENTIFIER), local: path.join(local, IDENTIFIER) };
}

export function checkWindowsAppData(): void {
  if (process.platform !== "win32") return;
  if (process.env.CI === "true" || process.env.GRAB_IT_E2E_REPLACE_APP_DATA === "1") return;
  throw new Error(
    "On Windows the smoke tests delete Grab-it's settings and Library in %APPDATA% and %LOCALAPPDATA%. " +
      "They run on CI; set GRAB_IT_E2E_REPLACE_APP_DATA=1 to run them here anyway.",
  );
}

export interface Sandbox {
  root: string;
  home: string;
  dataHome: string;
  configHome: string;
  cacheHome: string;
  appData: string;
  settingsFile: string;
  saveFolder: string;
  originals: string;
  recordings: string;
  exports: string;
}

export function sandboxAt(root: string): Sandbox {
  const dataHome = path.join(root, "data");
  const appData = process.platform === "win32" ? windowsAppDataFolders().roaming : path.join(dataHome, IDENTIFIER);
  const saveFolder = path.join(root, "captures");
  return {
    root,
    home: path.join(root, "home"),
    dataHome,
    configHome: path.join(root, "config"),
    cacheHome: path.join(root, "cache"),
    appData,
    settingsFile: path.join(appData, "settings.json"),
    saveFolder,
    originals: path.join(saveFolder, "originals"),
    recordings: path.join(saveFolder, "recordings"),
    exports: path.join(root, "exports"),
  };
}

export function createSandbox(root: string): Sandbox {
  const sandbox = sandboxAt(root);
  if (process.platform === "win32") {
    checkWindowsAppData();
    const { roaming, local } = windowsAppDataFolders();
    for (const dir of [roaming, local]) {
      fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
    }
  }
  for (const dir of [sandbox.home, sandbox.configHome, sandbox.cacheHome, sandbox.appData, sandbox.exports]) {
    fs.mkdirSync(dir, { recursive: true });
  }
  const settings = {
    saveFolder: sandbox.saveFolder,
    ai: { enabled: false, provider: "endpoint" },
    recording: { format: "gif" },
    appearance: { popupSeconds: 0, textScale: 100, hubScale: 100 },
  };
  fs.writeFileSync(sandbox.settingsFile, `${JSON.stringify(settings, null, 2)}\n`);
  return sandbox;
}

export function currentSandbox(): Sandbox {
  const root = process.env[SANDBOX_VAR];
  if (!root) throw new Error(`${SANDBOX_VAR} is not set; run the specs through e2e/wdio.conf.ts`);
  return sandboxAt(root);
}
