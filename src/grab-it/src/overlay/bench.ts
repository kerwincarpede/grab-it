import { flushSync } from "react-dom";
import { routeHasFlag } from "../routes";
import { overlayBenchConfig, overlayBenchLog } from "./api";

export function benchEnabled(hash: string = window.location.hash): boolean {
  return routeHasFlag(hash, "bench");
}

let switches: ReadonlySet<string> | null = null;
let marks: Record<string, number> = {};
let spans: Record<string, number> = {};

export function parseSwitches(config: string): Set<string> {
  return new Set(
    config
      .split(",")
      .map((switchName) => switchName.trim())
      .filter(Boolean),
  );
}

export function benchSwitch(name: string): boolean {
  return switches?.has(name) ?? false;
}

export function benchMark(name: string) {
  if (benchEnabled()) marks[name] = performance.now();
}

export function benchSpan(name: string, ms: number) {
  if (benchEnabled()) spans[name] = ms;
}

export function takeOpenMarks(): Record<string, number> {
  const base = marks.start ?? 0;
  const open: Record<string, number> = {};
  for (const [name, at] of Object.entries(marks)) open[name] = r1(at - base);
  for (const [name, ms] of Object.entries(spans)) open[name] = r1(ms);
  marks = {};
  spans = {};
  return open;
}

const CSS: Record<string, string> = {
  noblend: ".overlay-guide{mix-blend-mode:normal!important}",
  noguides: ".overlay-guide{display:none!important}",
  noselection: ".overlay-frame,.overlay-window{display:none!important}",
  nodim: ".overlay-dim{display:none!important}",
  leak: ".overlay,.overlay *{transition:all 0.01ms!important}",
  nowillchange:
    ".overlay-dim-piece,.overlay-frame-edge,.overlay-frame-tick,.overlay-frame .overlay-label{will-change:auto!important}",
  nohint: ".overlay-hint{display:none!important}",
  noimage: ".overlay-image{display:none!important}",
};

const STYLE_ID = "overlay-bench-style";

export async function setupBench(hash: string = window.location.hash): Promise<boolean> {
  switches = null;
  document.getElementById(STYLE_ID)?.remove();
  if (!benchEnabled(hash)) return false;
  const config = await overlayBenchConfig().catch(() => null);
  if (config === null) return false;
  switches = parseSwitches(config);
  const css = [...switches].map((name) => CSS[name] ?? "").filter(Boolean).join("\n");
  if (css) {
    const style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = css;
    document.head.appendChild(style);
  }
  return true;
}

function benchLog(line: unknown): Promise<void> {
  return overlayBenchLog(JSON.stringify(line)).catch(() => {});
}

function pct(sorted: number[], p: number) {
  if (!sorted.length) return 0;
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))];
}

const r1 = (v: number) => Math.round(v * 10) / 10;

const mean = (a: number[]) => (a.length ? a.reduce((x, y) => x + y, 0) / a.length : 0);

export interface PhaseStats {
  phase: string;
  ms: number;
  moves: number;
  frames: number;
  fps: number;
  frameP50: number;
  frameP95: number;
  frameMax: number;
  missed: number;
  scriptPerMove: number;
  scriptP95: number;
  renderPerFrame: number;
  renderP95: number;
  maxAt: number;
  scriptMax: number;
  renderMax: number;
  anims: number;
  behind: Record<string, string>;
}

const PROBES: Record<string, (el: HTMLElement) => number> = {
  ".overlay-guide-y": (el) => new DOMMatrixReadOnly(getComputedStyle(el).transform).e,
  ".overlay-selection:not(.overlay-window)": (el) => {
    const style = getComputedStyle(el);
    return parseFloat(style.left) + parseFloat(style.width);
  },
  ".overlay-frame-edge:nth-child(4)": (el) => new DOMMatrixReadOnly(getComputedStyle(el).transform).e,
  ".overlay-dim-piece:nth-child(4)": (el) => new DOMMatrixReadOnly(getComputedStyle(el).transform).e,
};

const SLOT_MS = 1000 / 120;

async function runPhase(
  phase: string,
  target: Element,
  ms: number,
  path: (t: number) => { x: number; y: number },
  buttons: number,
): Promise<PhaseStats> {
  const probing = benchSwitch("probe");
  const raw = benchSwitch("raw");
  let lastX: number | null = null;
  const behind: Record<string, [number, number]> = {};
  const frameTimes: number[] = [];
  const renders: number[] = [];
  const scripts: number[] = [];
  let running = true;
  const channel = new MessageChannel();
  let rafAt = 0;
  channel.port1.onmessage = () => renders.push(performance.now() - rafAt);
  const onFrame = (ts: number) => {
    if (!running) return;
    frameTimes.push(ts);
    if (probing && lastX !== null) {
      for (const [selector, paintedX] of Object.entries(PROBES)) {
        if (buttons === 0 && selector.startsWith(".overlay-dim")) continue;
        const el = document.querySelector<HTMLElement>(selector);
        if (!el) continue;
        const seen = (behind[selector] ??= [0, 0]);
        seen[1]++;
        if (Math.abs(paintedX(el) - lastX) > 0.5) seen[0]++;
      }
    }
    rafAt = performance.now();
    channel.port2.postMessage(0);
    requestAnimationFrame(onFrame);
  };
  requestAnimationFrame(onFrame);

  const start = performance.now();
  let moves = 0;
  let anims = 0;
  setTimeout(() => {
    anims = document.getAnimations().length;
  }, ms / 2);
  await new Promise<void>((resolve) => {
    const step = () => {
      const t = performance.now() - start;
      if (t >= ms) return resolve();
      const p = path(t / ms);
      const ev = new MouseEvent("mousemove", { clientX: p.x, clientY: p.y, buttons, bubbles: true });
      const s0 = performance.now();
      lastX = ev.clientX;
      if (raw) target.dispatchEvent(ev);
      else flushSync(() => target.dispatchEvent(ev));
      scripts.push(performance.now() - s0);
      moves++;
      const next = Math.ceil((performance.now() - start + 0.01) / SLOT_MS) * SLOT_MS;
      setTimeout(step, Math.max(0, start + next - performance.now()));
    };
    step();
  });
  running = false;
  const elapsed = performance.now() - start;
  channel.port1.close();

  return phaseStats({ phase, elapsed, moves, frameTimes, scripts, renders, anims, behind });
}

export interface PhaseSamples {
  phase: string;
  elapsed: number;
  moves: number;
  frameTimes: number[];
  scripts: number[];
  renders: number[];
  anims: number;
  behind: Record<string, [number, number]>;
}

export function phaseStats(samples: PhaseSamples): PhaseStats {
  const { phase, elapsed, moves, frameTimes, scripts, renders, anims, behind } = samples;
  const intervals = frameTimes.slice(1).map((t, i) => t - frameTimes[i]);
  let maxAt = 0;
  intervals.forEach((interval, i) => {
    if (interval > intervals[maxAt]) maxAt = i;
  });
  const sortedIntervals = [...intervals].sort((a, b) => a - b);
  const sortedScripts = [...scripts].sort((a, b) => a - b);
  const sortedRenders = renders.slice(1).sort((a, b) => a - b);
  const span = frameTimes.length > 1 ? frameTimes[frameTimes.length - 1] - frameTimes[0] : 0;
  return {
    phase,
    ms: Math.round(elapsed),
    moves,
    frames: frameTimes.length,
    fps: span > 0 ? r1((intervals.length / span) * 1000) : 0,
    frameP50: r1(pct(sortedIntervals, 0.5)),
    frameP95: r1(pct(sortedIntervals, 0.95)),
    frameMax: r1(sortedIntervals[sortedIntervals.length - 1] ?? 0),
    missed: intervals.filter((i) => i > 1.5 * SLOT_MS).length,
    scriptPerMove: r1(mean(scripts)),
    scriptP95: r1(pct(sortedScripts, 0.95)),
    renderPerFrame: r1(mean(sortedRenders)),
    renderP95: r1(pct(sortedRenders, 0.95)),
    maxAt: frameTimes.length > 1 ? Math.round(frameTimes[maxAt] - frameTimes[0]) : 0,
    scriptMax: r1(sortedScripts[sortedScripts.length - 1] ?? 0),
    renderMax: r1(sortedRenders[sortedRenders.length - 1] ?? 0),
    anims,
    behind: Object.fromEntries(
      Object.entries(behind).map(([selector, [late, all]]) => [selector, `${late}/${all}`]),
    ),
  };
}

export async function runBench(target: Element) {
  const w = window.innerWidth;
  const h = window.innerHeight;
  const open = takeOpenMarks();
  await benchLog({ open, viewport: [w, h, window.devicePixelRatio], off: [...(switches ?? [])] });
  await new Promise((resolve) => setTimeout(resolve, 400));
  const hover = await runPhase(
    "hover",
    target,
    2500,
    (t) => {
      const rows = 5;
      const row = Math.min(rows - 1, Math.floor(t * rows));
      const f = t * rows - row;
      const x = row % 2 === 0 ? f : 1 - f;
      return { x: 40 + x * (w - 80), y: 60 + ((row + 0.5) / rows) * (h - 120) };
    },
    0,
  );
  void benchLog(hover);
  const anchor = { x: 150, y: 150 };
  target.dispatchEvent(
    new MouseEvent("mousedown", {
      clientX: anchor.x,
      clientY: anchor.y,
      button: 0,
      buttons: 1,
      bubbles: true,
    }),
  );
  const drag = await runPhase(
    "drag",
    target,
    3000,
    (t) => {
      const a = t * Math.PI * 4;
      return {
        x: anchor.x + 40 + (w - anchor.x - 120) * (0.5 + 0.5 * Math.sin(a)),
        y: anchor.y + 40 + (h - anchor.y - 120) * (0.5 + 0.5 * Math.sin(a * 0.75 + 1)),
      };
    },
    1,
  );
  await benchLog(drag);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
}
