import { execFileSync, spawn, spawnSync, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { checkWindowsAppData, createSandbox, RECORDING_FIXTURE, sandboxAt, SANDBOX_VAR } from "./support/sandbox";

const e2eDir = import.meta.dirname;
const projectDir = path.resolve(e2eDir, "..");
const application = path.join(
  projectDir,
  "src-tauri",
  "target",
  "debug",
  process.platform === "win32" ? "grab-it.exe" : "grab-it",
);
const fixture = path.join(e2eDir, "fixtures", "screen.png");
const PLACEHOLDER_PORT = 4444;

process.env.GRAB_IT_E2E_RUN ??= fs.mkdtempSync(path.join(os.tmpdir(), "grab-it-e2e-"));
const runDir = process.env.GRAB_IT_E2E_RUN;
fs.mkdirSync(runDir, { recursive: true });

let xvfb: ChildProcess | undefined;
let tauriDriver: ChildProcess | undefined;

function onPath(command: string): string | undefined {
  const extensions = process.platform === "win32" ? [".exe", ".cmd", ""] : [""];
  for (const dir of (process.env.PATH ?? "").split(path.delimiter)) {
    for (const extension of extensions) {
      const candidate = path.join(dir, command + extension);
      if (dir && fs.existsSync(candidate)) return candidate;
    }
  }
  return undefined;
}

function tauriDriverPath(): string {
  const cargoBin = path.join(os.homedir(), ".cargo", "bin", process.platform === "win32" ? "tauri-driver.exe" : "tauri-driver");
  const found = process.env.TAURI_DRIVER ?? onPath("tauri-driver") ?? (fs.existsSync(cargoBin) ? cargoBin : undefined);
  if (!found) throw new Error("tauri-driver not found: install it with `cargo install tauri-driver --locked`");
  return found;
}

function msedgedriverPath(): string {
  const found = process.env.MSEDGEDRIVER ?? onPath("msedgedriver");
  if (!found) {
    throw new Error("msedgedriver not found: download the one matching your WebView2 version, and set MSEDGEDRIVER or put it on PATH");
  }
  return found;
}

function msedgedriverWrapper(sandboxRoot: string): string {
  const wrapper = path.join(sandboxRoot, "msedgedriver.cmd");
  const quoted = (value: string) => `"${value.replaceAll("%", "%%")}"`;
  const log = `--log-path=${path.join(sandboxRoot, "msedgedriver.log")}`;
  fs.writeFileSync(wrapper, `@echo off\r\n${quoted(msedgedriverPath())} %* --verbose ${quoted(log)}\r\n`);
  return wrapper;
}

function saveWindowsProcesses(sandboxRoot: string, when: string): void {
  const script =
    "Get-CimInstance Win32_Process | Where-Object { $_.Name -in 'grab-it.exe','msedgewebview2.exe','msedgedriver.exe','tauri-driver.exe','cmd.exe' } | " +
    "Format-List ProcessId,ParentProcessId,Name,CommandLine | Out-String -Width 4096";
  const listed = spawnSync("powershell", ["-NoProfile", "-NonInteractive", "-Command", script], { encoding: "utf8", timeout: 30_000 });
  const text = `${listed.stdout ?? ""}${listed.stderr ?? ""}${listed.error ? String(listed.error) : ""}`;
  fs.appendFileSync(path.join(sandboxRoot, "processes.txt"), `== ${when}, ${new Date().toISOString()}\n${text.trim()}\n\n`);
}

let sessionStartSnapshot: NodeJS.Timeout | undefined;

function appRunning(): boolean {
  try {
    const listed = execFileSync("tasklist", ["/FI", "IMAGENAME eq grab-it.exe", "/NH"], { encoding: "utf8" });
    return listed.toLowerCase().includes("grab-it.exe");
  } catch {
    return false;
  }
}

async function stopWindowsApp(): Promise<void> {
  checkWindowsAppData();
  const deadline = Date.now() + 15_000;
  while (appRunning()) {
    if (Date.now() > deadline) throw new Error("grab-it.exe is still running 15 seconds after its session ended");
    spawnSync("taskkill", ["/im", "grab-it.exe", "/t", "/f"], { stdio: "ignore" });
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

async function startXvfb(): Promise<void> {
  if (process.platform !== "linux" || process.env.GRAB_IT_E2E_DISPLAY === "inherit") return;
  const binary = onPath("Xvfb");
  if (!binary) {
    if (!process.env.DISPLAY) throw new Error("No DISPLAY and no Xvfb: install xvfb, or run under xvfb-run");
    console.warn(`Xvfb not found; using DISPLAY ${process.env.DISPLAY}`);
    return;
  }
  const server = spawn(binary, ["-displayfd", "3", "-screen", "0", "1920x1080x24", "-nolisten", "tcp", "-ac"], {
    stdio: ["ignore", "ignore", "pipe", "pipe"],
  });
  xvfb = server;
  const display = await new Promise<string>((resolve, reject) => {
    let text = "";
    const timer = setTimeout(() => reject(new Error("Xvfb did not start within 10 seconds")), 10_000);
    server.stdio[3]?.on("data", (chunk: Buffer) => {
      text += chunk.toString();
      if (text.includes("\n")) {
        clearTimeout(timer);
        resolve(text.trim());
      }
    });
    server.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Xvfb exited with ${code}`));
    });
  });
  process.env.DISPLAY = `:${display}`;
}

async function freePorts(count: number): Promise<number[]> {
  const servers = await Promise.all(
    Array.from(
      { length: count },
      () =>
        new Promise<net.Server>((resolve, reject) => {
          const server = net.createServer();
          server.once("error", reject);
          server.listen(0, "127.0.0.1", () => resolve(server));
        }),
    ),
  );
  const ports = servers.map((server) => (server.address() as net.AddressInfo).port);
  await Promise.all(servers.map((server) => new Promise((resolve) => server.close(resolve))));
  return ports;
}

async function waitForDriver(driver: ChildProcess, port: number, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    if (driver.exitCode !== null || driver.signalCode !== null) {
      throw new Error(`tauri-driver exited (${driver.exitCode ?? driver.signalCode}) before it was ready`);
    }
    try {
      await fetch(`http://127.0.0.1:${port}/status`, { signal: AbortSignal.timeout(2_000) });
      return;
    } catch {
    }
    if (Date.now() > deadline) {
      throw new Error(`tauri-driver on port ${port} did not reach its native driver within ${timeoutMs / 1000} seconds`);
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

function driverPidFile(sandboxRoot: string): string {
  return path.join(sandboxRoot, "tauri-driver.pid");
}

function stopProcessTree(pid: number): void {
  try {
    if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(pid), "/t", "/f"], { stdio: "ignore" });
    else process.kill(-pid, "SIGTERM");
  } catch {
  }
}

function stopTauriDriver(): void {
  const driver = tauriDriver;
  tauriDriver = undefined;
  if (driver?.pid) stopProcessTree(driver.pid);
  const sandboxRoot = process.env[SANDBOX_VAR];
  if (sandboxRoot) fs.rmSync(driverPidFile(sandboxRoot), { force: true });
}

async function startTauriDriver(sandboxRoot: string, port: number, nativePort: number): Promise<void> {
  const env = appEnvironment(sandboxRoot);
  const log = fs.openSync(path.join(sandboxRoot, "tauri-driver.log"), "a");
  const driverArgs = [tauriDriverPath(), "--port", String(port), "--native-port", String(nativePort)];
  if (process.platform === "win32") driverArgs.push("--native-driver", msedgedriverWrapper(sandboxRoot));
  const dbus = process.platform === "linux" ? onPath("dbus-run-session") : undefined;
  if (process.platform === "linux" && !dbus) {
    env.DBUS_SESSION_BUS_ADDRESS = `unix:path=${path.join(sandboxRoot, "no-session-bus")}`;
  }
  const [command, args] = dbus ? [dbus, ["--", ...driverArgs]] : [driverArgs[0], driverArgs.slice(1)];
  const driver = spawn(command, args, {
    env,
    stdio: ["ignore", log, log],
    detached: process.platform !== "win32",
  });
  tauriDriver = driver;
  if (driver.pid) fs.writeFileSync(driverPidFile(sandboxRoot), `${driver.pid}\n`);
  await waitForDriver(driver, port, 30_000);
}

async function saveFailureScreenshot(parent: string | undefined, title: string): Promise<void> {
  const name = `${parent ?? ""} ${title}`.replace(/[^\w.-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 120);
  const dir = path.join(runDir, "screenshots");
  try {
    fs.mkdirSync(dir, { recursive: true });
    await browser.saveScreenshot(path.join(dir, `${process.env[SANDBOX_VAR] ? path.basename(process.env[SANDBOX_VAR]) : "session"}-${name}.png`));
  } catch (err) {
    console.warn(`No screenshot for "${title}": ${String(err)}`);
  }
}

function addRecording(sandboxRoot: string): void {
  const { recordings } = sandboxAt(sandboxRoot);
  fs.mkdirSync(recordings, { recursive: true });
  fs.copyFileSync(path.join(e2eDir, "fixtures", RECORDING_FIXTURE), path.join(recordings, RECORDING_FIXTURE));
}

function appEnvironment(sandboxRoot: string): NodeJS.ProcessEnv {
  const sandbox = createSandbox(sandboxRoot);
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    [SANDBOX_VAR]: sandbox.root,
    GRAB_IT_E2E_CAPTURE: fixture,
  };
  if (process.platform === "win32") {
    return env;
  }
  Object.assign(env, {
    HOME: sandbox.home,
    XDG_DATA_HOME: sandbox.dataHome,
    XDG_CONFIG_HOME: sandbox.configHome,
    XDG_CACHE_HOME: sandbox.cacheHome,
  });
  if (process.platform === "linux") {
    delete env.WAYLAND_DISPLAY;
    env.XDG_SESSION_TYPE = "x11";
    env.GDK_BACKEND = "x11";
    env.WEBKIT_DISABLE_DMABUF_RENDERER = "1";
    env.WEBKIT_DISABLE_COMPOSITING_MODE = "1";
    env.LIBGL_ALWAYS_SOFTWARE = "1";
  }
  return env;
}

export const config: WebdriverIO.Config = {
  runner: "local",
  hostname: "127.0.0.1",
  port: PLACEHOLDER_PORT,
  specs: [path.join(e2eDir, "specs", "*.ts")],
  maxInstances: 1,
  capabilities: [
    {
      "wdio:enforceWebDriverClassic": true,
      "tauri:options": {
        application,
        args: ["--open=library"],
      },
    },
  ],
  logLevel: "info",
  outputDir: path.join(runDir, "logs"),
  bail: 0,
  waitforTimeout: 20_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: process.platform === "win32" ? 0 : 1,
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: {
    ui: "bdd",
    timeout: 180_000,
  },

  afterTest: async (test, _context, { passed }) => {
    if (!passed) await saveFailureScreenshot(test.parent, test.title);
  },

  afterHook: async (test, _context, { passed }) => {
    if (!passed) await saveFailureScreenshot(test.parent, test.title);
  },

  onPrepare: async () => {
    if (!fs.existsSync(application)) {
      throw new Error(`No e2e build at ${application}: run \`npm run e2e\`, which builds it with --features e2e`);
    }
    checkWindowsAppData();
    if (process.platform === "win32") msedgedriverPath();
    await startXvfb();
    console.log(`Smoke test data and logs: ${runDir}`);
  },

  beforeSession: async (config, _capabilities, specs, cid) => {
    const sandboxRoot = path.join(runDir, `session-${cid}`);
    process.env[SANDBOX_VAR] = sandboxRoot;
    if (path.basename(specs[0] ?? "") === "recording.ts") addRecording(sandboxRoot);
    const [port, nativePort] = await freePorts(2);
    config.port = port;
    process.once("exit", stopTauriDriver);
    if (process.platform === "win32") await stopWindowsApp();
    try {
      await startTauriDriver(sandboxRoot, port, nativePort);
      if (process.platform === "win32") {
        sessionStartSnapshot = setTimeout(() => saveWindowsProcesses(sandboxRoot, "40 seconds into the session start"), 40_000).unref();
      }
    } catch (err) {
      stopTauriDriver();
      console.error(`[${cid}] tauri-driver did not start, so ${path.basename(specs[0] ?? "this spec")} fails: ${String(err)}`);
      throw err;
    }
  },

  before: () => {
    clearTimeout(sessionStartSnapshot);
  },

  after: (result) => {
    clearTimeout(sessionStartSnapshot);
    const sandboxRoot = process.env[SANDBOX_VAR];
    if (process.platform === "win32" && result !== 0 && sandboxRoot) saveWindowsProcesses(sandboxRoot, "after the failure");
  },

  afterSession: async () => {
    const started = tauriDriver !== undefined;
    stopTauriDriver();
    if (process.platform === "win32" && started) await stopWindowsApp();
  },

  onWorkerEnd: (cid) => {
    const pidFile = driverPidFile(path.join(runDir, `session-${cid}`));
    if (!fs.existsSync(pidFile)) return;
    const pid = Number(fs.readFileSync(pidFile, "utf8").trim());
    if (pid > 0) stopProcessTree(pid);
    fs.rmSync(pidFile, { force: true });
  },

  onComplete: () => {
    xvfb?.kill();
    console.log(`Smoke test data and logs kept in ${runDir}`);
  },
};
