const MODIFIER_KEYS = new Set(["Control", "Alt", "Shift", "Meta", "AltGraph", "OS"]);

const NAMED_CODES: Record<string, string> = {
  PrintScreen: "PrintScreen",
  Pause: "Pause",
  ScrollLock: "ScrollLock",
  Space: "Space",
  Enter: "Enter",
  Tab: "Tab",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
};

const CHARACTER_CODES: Record<string, string> = {
  Minus: "-",
  Equal: "=",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  BracketLeft: "[",
  BracketRight: "]",
  Backquote: "`",
};

const CHARACTERS = new Set(Object.values(CHARACTER_CODES));

const SHIFTED: Record<string, string> = {
  _: "-",
  "+": "=",
  "<": ",",
  ">": ".",
  "?": "/",
  "|": "\\",
  ":": ";",
  '"': "'",
  "{": "[",
  "}": "]",
  "~": "`",
};

const WINDOWS_KEYS: Record<number, string> = {
  0xba: ";",
  0xbb: "=",
  0xbc: ",",
  0xbd: "-",
  0xbe: ".",
  0xbf: "/",
  0xc0: "`",
  0xdb: "[",
  0xdc: "\\",
  0xdd: "]",
  0xde: "'",
};

function positionName(code: string): string | null {
  return /^(?:Key|Digit)([A-Z0-9])$/.exec(code)?.[1] ?? CHARACTER_CODES[code] ?? null;
}

function windowsName(keyCode: number): string | null {
  const typed = String.fromCharCode(keyCode);
  return /^[A-Z0-9]$/.test(typed) ? typed : (WINDOWS_KEYS[keyCode] ?? null);
}

function typedName({ key, code, shiftKey }: KeyPress): string | null {
  if (/^[a-z0-9]$/i.test(key)) return key.toUpperCase();
  const position = positionName(code);
  if (/^Digit/.test(code)) return position;
  if (CHARACTERS.has(key) && (!shiftKey || key === position)) return key;
  if (shiftKey && SHIFTED[key] === position) return position;
  const otherScript = /^[\p{L}\p{M}]$/u.test(key) && !/\p{Script=Latin}/u.test(key);
  return /^Key/.test(code) && (otherScript || key === "ı") ? position : null;
}

function keyName(event: KeyPress, platform: Platform): string | null {
  const { code } = event;
  if (code in NAMED_CODES) return NAMED_CODES[code];
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (/^F(1[3-9]|2[0-4])$/.test(event.key)) return event.key;
  if (/^Numpad[0-9]$/.test(code)) return code;
  if (code.startsWith("Numpad")) return null;
  if (platform === "mac") return positionName(code);
  return platform === "windows" ? windowsName(event.keyCode) : typedName(event);
}

export type Platform = "mac" | "windows" | "linux";

export interface KeyPress {
  code: string;
  keyCode: number;
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export function isModifier({ key, code }: Pick<KeyPress, "key" | "code">): boolean {
  return MODIFIER_KEYS.has(key) || isSuper({ key, code }) || /^(?:Control|Shift|Alt)(?:Left|Right)$/.test(code);
}

export function isSuper({ key, code }: Pick<KeyPress, "key" | "code">): boolean {
  return key === "Super" || /^(?:Meta|OS)(?:Left|Right)$/.test(code);
}

export function acceleratorFromEvent(event: KeyPress, platform: Platform): string | null {
  if (isModifier(event)) return null;
  const key = keyName(event, platform);
  if (!key) return null;
  const isMac = platform === "mac";
  const parts: string[] = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.altKey) parts.push(isMac ? "Option" : "Alt");
  if (event.shiftKey) parts.push("Shift");
  if (event.metaKey) parts.push(isMac ? "Cmd" : "Super");
  parts.push(key);
  return parts.join("+");
}

export function worksEverywhere(accelerator: string): boolean {
  const keys = acceleratorKeys(accelerator);
  return (
    /^(PrintScreen|Pause|ScrollLock|F\d+)$/.test(keys[keys.length - 1] ?? "") ||
    keys.slice(0, -1).some((key) => key !== "Shift")
  );
}

export function isMacPlatform(): boolean {
  return typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);
}

export function currentPlatform(): Platform {
  if (isMacPlatform()) return "mac";
  return typeof navigator !== "undefined" && /Win/i.test(navigator.platform) ? "windows" : "linux";
}

export function acceleratorKeys(accelerator: string): string[] {
  return accelerator
    .split("+")
    .map((key) => key.trim())
    .filter((key) => key.length > 0);
}
