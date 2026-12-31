import type { ReactNode } from "react";
import {
  ColourIcon,
  PhotoIcon,
  RecordIcon,
  RegionIcon,
  ScreenIcon,
  ScrollIcon,
  TextIcon,
  WindowIcon,
} from "../app/icons";
import type { CaptureKind } from "../app/api";

export type Tool = "region" | "window" | "screen" | "text" | "color" | "record" | "scroll";

export interface ToolInfo {
  tool: Tool;
  label: string;
  icon: ReactNode;
  hotkey?: CaptureKind;
  title?: string;
  use: string;
}

export const TARGETS: ToolInfo[] = [
  { tool: "region", label: "Region", icon: <RegionIcon />, hotkey: "region", use: "Drag an area, or click a window." },
  { tool: "window", label: "Window", icon: <WindowIcon />, hotkey: "window", use: "Click a window, or press Enter for the one under the pointer." },
  { tool: "screen", label: "Screen", icon: <ScreenIcon />, hotkey: "screen", use: "Click, or press Enter, to capture every monitor." },
];
export const TOOL_ITEMS: ToolInfo[] = [
  { tool: "text", label: "Text", title: "Capture text", icon: <TextIcon />, hotkey: "text", use: "Drag over text or a code to copy it." },
  { tool: "color", label: "Colour", title: "Pick a colour", icon: <ColourIcon />, hotkey: "colour", use: "Click a pixel, or press Enter, to copy its colour." },
  { tool: "record", label: "Record", icon: <RecordIcon />, hotkey: "record", use: "Choose what to record, then start a recording." },
  { tool: "scroll", label: "Scroll", title: "Scrolling capture", icon: <ScrollIcon />, use: "Choose an area or window and stitch it as it scrolls." },
];
export const TOOLS: ToolInfo[] = [...TARGETS, ...TOOL_ITEMS];

export type Mode = "capture" | "record" | "text" | "color" | "scroll";

export interface ModeInfo {
  mode: Mode;
  label: string;
  icon: ReactNode;
  hotkey?: CaptureKind;
  title?: string;
  use: string;
}

const toolInfo = (tool: Tool) => TOOL_ITEMS.find((each) => each.tool === tool) as ToolInfo;

export const MODES: ModeInfo[] = [
  { mode: "capture", label: "Capture", icon: <PhotoIcon />, hotkey: "region", use: "Captures a region, a window or the screen." },
  ...(["record", "text", "color", "scroll"] as const).map((mode) => {
    const { label, title, icon, hotkey, use } = toolInfo(mode);
    return { mode, label, title, icon, hotkey, use };
  }),
];

export function modeOf(tool: Tool): Mode {
  return tool === "region" || tool === "window" || tool === "screen" ? "capture" : tool;
}

export const TIMER_STEPS = [0, 3, 5, 10];
export const TIMER_KEY = TOOLS.length + 1;

export type RatioId = "free" | "16:9" | "4:3" | "1:1";
export const RATIOS: { id: RatioId; label: string; value: number | null }[] = [
  { id: "free", label: "Free", value: null },
  { id: "16:9", label: "16:9", value: 16 / 9 },
  { id: "4:3", label: "4:3", value: 4 / 3 },
  { id: "1:1", label: "1:1", value: 1 },
];

export type ToolbarLayout = "wide" | "compact" | "folded" | "stacked";

export function toolbarLayout(width: number): ToolbarLayout {
  if (width < 1080) return "stacked";
  if (width < 1180) return "folded";
  if (width < 1440) return "compact";
  return "wide";
}
