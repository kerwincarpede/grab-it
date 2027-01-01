interface Press {
  key: string;
  code?: string;
  shiftKey?: boolean;
}

const NOT_LATIN = /^(?!.*[\p{Script=Latin}µ])[\p{L}\p{M}]+$/u;
const MARKS: Record<string, string> = { BracketLeft: "[", BracketRight: "]", Comma: ",", Minus: "-", Equal: "=", Slash: "/" };

export function shortcutKey({ key, code = "" }: Press): string {
  const typed = key.toLowerCase();
  if (!NOT_LATIN.test(typed)) return typed;
  return /^Key([A-Z])$/.exec(code)?.[1].toLowerCase() ?? MARKS[code] ?? typed;
}

export function shortcutDigit({ key, code = "", shiftKey }: Press): string | null {
  if (/^[0-9]$/.test(key)) return key;
  return shiftKey ? null : (/^Digit([0-9])$/.exec(code)?.[1] ?? null);
}
