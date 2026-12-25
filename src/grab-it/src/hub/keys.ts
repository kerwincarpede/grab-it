import { acceleratorKeys } from "../settings/accelerator";

const MAC_KEYS: Record<string, string> = {
  Cmd: "⌘",
  Command: "⌘",
  CmdOrCtrl: "⌘",
  Shift: "⇧",
  Alt: "⌥",
  Option: "⌥",
  Ctrl: "⌃",
  Control: "⌃",
};

export function shortcutLabel(accelerator: string, mac = /Mac/.test(navigator.userAgent)): string {
  const keys = acceleratorKeys(accelerator);
  return mac ? keys.map((key) => MAC_KEYS[key] ?? key).join("") : keys.join("+");
}

export function keyCaps(accelerator: string, mac = /Mac/.test(navigator.userAgent)): string[] {
  const keys = acceleratorKeys(accelerator);
  return mac ? keys.map((key) => MAC_KEYS[key] ?? key) : keys;
}
