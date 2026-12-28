import type { OcrLine } from "../library/api";
import { DEFAULT_PIXEL_SIZE, newId } from "./tools";
import type { BlurShape, Point, Rect, Style } from "./model";

export type DetailKind = "email" | "phone" | "card" | "address";

interface IndexedWord {
  line: number;
  start: number;
  end: number;
  rect: Rect;
}

interface TextIndex {
  text: string;
  words: IndexedWord[];
}

function indexText(lines: OcrLine[]): TextIndex {
  let text = "";
  const words: IndexedWord[] = [];
  lines.forEach((line, lineIndex) => {
    if (lineIndex > 0) text += "\n";
    line.words.forEach((word, wordIndex) => {
      if (wordIndex > 0) text += " ";
      const start = text.length;
      text += word.text;
      words.push({ line: lineIndex, start, end: text.length, rect: rectOf(word) });
    });
  });
  return { text, words };
}

function rectOf({ x, y, width, height }: Rect): Rect {
  return { x, y, width, height };
}

function union(a: Rect, b: Rect): Rect {
  const x = Math.min(a.x, b.x);
  const y = Math.min(a.y, b.y);
  return {
    x,
    y,
    width: Math.max(a.x + a.width, b.x + b.width) - x,
    height: Math.max(a.y + a.height, b.y + b.height) - y,
  };
}

function rectsForSpan(index: TextIndex, start: number, end: number): Rect[] {
  const byLine = new Map<number, Rect>();
  for (const word of index.words) {
    if (word.start >= end || word.end <= start) continue;
    const seen = byLine.get(word.line);
    byLine.set(word.line, seen ? union(seen, word.rect) : word.rect);
  }
  return [...byLine.values()].filter((rect) => rect.width > 0 && rect.height > 0);
}

export function luhn(number: string): boolean {
  const digits = number.replace(/\D/g, "");
  if (digits.length === 0) return false;
  let sum = 0;
  for (let i = 0; i < digits.length; i++) {
    let digit = Number(digits[digits.length - 1 - i]);
    if (i % 2 === 1) {
      digit *= 2;
      if (digit > 9) digit -= 9;
    }
    sum += digit;
  }
  return sum % 10 === 0;
}

const EMAIL = /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}/g;
const DIGIT_RUN = /\d+(?:[ -]\d+)*/g;
const DATE = /(?<![\w+.-])(?:(?:19|20)\d{2}([-./])\d{1,2}\1\d{1,2}|\d{1,2}([-./])\d{1,2}\2(?:19|20)\d{2})(?![\w-]|\.\d)/g;
const TIME = /(?<![\w+.:-])\d{1,2}:\d{2}(?::\d{2}(?:[.,]\d+)?)?(?![\w:-])/g;
const PHONE = /(?<![\w+.-])(?:\+\d{1,3}[ .-]?)?(?:\(\d{1,4}\)[ .-]?)?\d{1,4}(?:[ .-]?\d{2,4}){1,5}(?![\w-])/g;
const DATE_LIKE = /^(?:\d{4}[-./]\d{1,2}[-./]\d{1,2}|\d{1,2}[-./]\d{1,2}[-./]\d{2,4})$/;
const STREET_SUFFIXES = [
  "Street", "St", "Avenue", "Ave", "Road", "Rd", "Boulevard", "Blvd", "Lane", "Ln", "Drive", "Dr",
  "Court", "Ct", "Place", "Pl", "Way", "Terrace", "Ter", "Parkway", "Pkwy", "Highway", "Hwy",
  "Circle", "Cir", "Square", "Sq", "Crescent", "Cres", "Alley",
].flatMap((suffix) => [suffix, suffix.toUpperCase()]);
const ADDRESS_GAP = String.raw`(?:[ \t]+|[ \t]*\n[ \t]*)`;
const STREET_WORD = String.raw`(?:[A-Z][\w.'-]*|\d+(?:st|nd|rd|th))`;
const ADDRESS = new RegExp(
  String.raw`(?<![\w-])\d{1,6}[A-Za-z]?${ADDRESS_GAP}(?:${STREET_WORD}${ADDRESS_GAP}){1,4}(?:${STREET_SUFFIXES.join("|")})\b\.?`,
  "g",
);

function digitCount(text: string): number {
  return text.replace(/\D/g, "").length;
}

interface Span {
  kind: DetailKind;
  start: number;
  end: number;
}

function spans(text: string, pattern: RegExp, kind: DetailKind, keep: (match: string) => boolean): Span[] {
  const found: Span[] = [];
  for (const match of text.matchAll(pattern)) {
    if (match.index === undefined || !keep(match[0])) continue;
    found.push({ kind, start: match.index, end: match.index + match[0].length });
  }
  return found;
}

function isCard(number: string): boolean {
  const digits = digitCount(number);
  return digits >= 13 && digits <= 19 && luhn(number);
}

function cardSpans(text: string): Span[] {
  const found: Span[] = [];
  const add = (start: number, end: number) => {
    const last = found[found.length - 1];
    if (last && start < last.end) last.end = Math.max(last.end, end);
    else found.push({ kind: "card", start, end });
  };
  for (const run of text.matchAll(DIGIT_RUN)) {
    const groups = [...run[0].matchAll(/\d+/g)].map((group) => ({ start: run.index + group.index, length: group[0].length }));
    groups.forEach((first, from) => {
      for (let to = from; to < groups.length; to += 1) {
        const end = groups[to].start + groups[to].length;
        const whole = from === 0 && to === groups.length - 1;
        if ((whole || groups.slice(from, Math.max(from + 1, to)).every((group) => group.length >= 4)) && isCard(text.slice(first.start, end))) {
          add(first.start, end);
        }
      }
    });
  }
  return found;
}

function without(text: string, taken: Span[]): string {
  return taken.reduce((left, { start, end }) => left.slice(0, start) + "\n".repeat(end - start) + left.slice(end), text);
}

const blank = (text: string, pattern: RegExp) => text.replace(pattern, (match) => "\n".repeat(match.length));

export interface Detail {
  kind: DetailKind;
  text: string;
  rects: Rect[];
}

export function findDetails(lines: OcrLine[]): Detail[] {
  const index = indexText(lines);
  const { text } = index;
  const emails = spans(text, EMAIL, "email", () => true);
  const undated = blank(blank(without(text, emails), DATE), TIME);
  const cards = cardSpans(undated);
  const phones = spans(without(undated, cards), PHONE, "phone", (match) => {
    const digits = digitCount(match);
    return digits >= 7 && digits <= 15 && !DATE_LIKE.test(match);
  });
  const addresses = spans(text, ADDRESS, "address", (match) => match.split("\n").length <= 2);
  return [...emails, ...cards, ...phones, ...addresses]
    .sort((a, b) => a.start - b.start)
    .map((span) => ({
      kind: span.kind,
      text: text.slice(span.start, span.end),
      rects: rectsForSpan(index, span.start, span.end),
    }))
    .filter((detail) => detail.rects.length > 0);
}

export function bareWord(text: string): string {
  return text.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function findWord(lines: OcrLine[], word: string): Rect[] {
  const bare = bareWord(word);
  if (bare === "") return [];
  const pattern = new RegExp(`(?<![\\p{L}\\p{N}])${escapeRegExp(bare)}(?![\\p{L}\\p{N}])`, "iu");
  return lines
    .flatMap((line) => line.words)
    .filter((candidate) => pattern.test(candidate.text))
    .map(rectOf)
    .filter((rect) => rect.width > 0 && rect.height > 0);
}

export function wordAt(lines: OcrLine[], at: Point): string | null {
  for (const line of lines) {
    for (const word of line.words) {
      if (at.x >= word.x && at.x <= word.x + word.width && at.y >= word.y && at.y <= word.y + word.height) {
        return bareWord(word.text) === "" ? null : word.text;
      }
    }
  }
  return null;
}

export const BLUR_PADDING = 2;

export function padded(rect: Rect, bounds?: { width: number; height: number }): Rect {
  let x = rect.x - BLUR_PADDING;
  let y = rect.y - BLUR_PADDING;
  let right = rect.x + rect.width + BLUR_PADDING;
  let bottom = rect.y + rect.height + BLUR_PADDING;
  if (bounds) {
    x = Math.max(0, x);
    y = Math.max(0, y);
    right = Math.min(bounds.width, right);
    bottom = Math.min(bounds.height, bottom);
  }
  return { x, y, width: Math.max(0, right - x), height: Math.max(0, bottom - y) };
}

export function blursFor(rects: Rect[], style: Style, bounds?: { width: number; height: number }): BlurShape[] {
  const seen = new Set<string>();
  const shapes: BlurShape[] = [];
  for (const rect of rects) {
    const box = padded(rect, bounds);
    const key = `${box.x},${box.y},${box.width},${box.height}`;
    if (seen.has(key) || box.width <= 0 || box.height <= 0) continue;
    seen.add(key);
    shapes.push({
      id: newId(),
      type: "blur",
      ...box,
      pixelSize: DEFAULT_PIXEL_SIZE,
      ...(style.blurMode === "blur" ? { mode: "blur" as const } : {}),
    });
  }
  return shapes;
}
