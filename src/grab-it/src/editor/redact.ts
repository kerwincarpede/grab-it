import type { OcrLine } from "../library/api";
import { coverStrength } from "./cover";
import { DEFAULT_PIXEL_SIZE, type BlurShape, type Point, type Rect, type Style } from "./model";
import { blurModeFields, newId } from "./tools";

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

function continues(line: Rect, next: Rect): boolean {
  const overlap = Math.min(line.y + line.height, next.y + next.height) - Math.max(line.y, next.y);
  const right = line.x + line.width;
  if (overlap <= 0 || overlap * 2 < Math.min(line.height, next.height)) return false;
  if (next.x < line.x || next.x + next.width <= right) return false;
  const height = (line.height + next.height) / 2;
  const gap = next.x - right;
  return gap >= -height * 0.5 && gap <= height * 1.1;
}

function joinFragments(lines: OcrLine[]): Pick<OcrLine, "words">[] {
  const joined: { rect: Rect; words: OcrLine["words"] }[] = [];
  for (const line of lines) {
    const last = joined[joined.length - 1];
    if (last && continues(last.rect, line)) {
      last.rect = union(last.rect, line);
      last.words.push(...line.words);
    } else {
      joined.push({ rect: rectOf(line), words: [...line.words] });
    }
  }
  return joined;
}

const LOOKALIKES: Record<string, string> = {
  А: "A", В: "B", С: "C", Е: "E", Н: "H", І: "I", К: "K", М: "M", О: "O", Р: "P", Т: "T", Х: "X",
  а: "a", с: "c", е: "e", і: "i", о: "o", р: "p", х: "x", у: "y",
};

function indexText(lines: OcrLine[]): TextIndex {
  let text = "";
  const words: IndexedWord[] = [];
  joinFragments(lines).forEach((line, lineIndex) => {
    if (lineIndex > 0) text += "\n";
    line.words.forEach((word, wordIndex) => {
      if (wordIndex > 0) text += " ";
      const start = text.length;
      text += word.text.replace(/[\u0400-\u04ff]/g, (letter) => LOOKALIKES[letter] ?? letter);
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
  let first = 0;
  for (let beyond = index.words.length; first < beyond; ) {
    const middle = (first + beyond) >> 1;
    if (index.words[middle].end <= start) first = middle + 1;
    else beyond = middle;
  }
  for (let i = first; i < index.words.length && index.words[i].start < end; i += 1) {
    const word = index.words[i];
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

const LOCAL = String.raw`(?:(?<![\w.@/-])[A-Za-z][\w%+-]*(?:\. | (?=\.)))?[A-Za-z0-9._%+-]+`;
const LABEL = "[A-Za-z0-9-]+";
const ENDING = String.raw`(?:c[o0][mn]?|[o0]r[gqo]|net|edu|gov|info|biz|[z27]a|uk|io|ai|de|fr|nl|eu|ca|au|nz|app|dev)(?![\w@-])`;
const DOMAIN = String.raw`(?:${LABEL} )?${LABEL}(?:\.${LABEL})*(?:[.,:] ?(?:${LABEL}[.,:] ?)?${ENDING})+`;
const ANY_DOMAIN = String.raw`${LABEL}(?:\.${LABEL})*\.[A-Za-z]{2,}`;
const EMAIL = new RegExp(`${LOCAL}(?:[:;,(]{0,2}@(?:${DOMAIN}|${ANY_DOMAIN})|(?: @|@ )${DOMAIN})`, "iy");
const WORD_START = String.raw`(?<![\w.@/:=?&%+-])(?!www\.)`;
const MISREAD_AT = [
  new RegExp(String.raw`${WORD_START}${LOCAL}(?:[?©®€¢]|[¿‚]+ ?[¿‚]* ?)${DOMAIN}`, "gi"),
  new RegExp(String.raw`${WORD_START}(?:[A-Za-z]\w*\. [A-Za-z]|[A-Za-z][A-Za-z_%+-]*[.\d])[\w.%+-]*(?<=[a-z\d])[GQ](?=[a-z])(?:${DOMAIN})`, "g"),
  new RegExp(String.raw`${WORD_START}(?:[A-Za-z]\w*\. )?[A-Za-z][\w.%+-]*[a-z]{2}0(?=[a-z]{3})(?:${DOMAIN})`, "g"),
];
const DIGIT_RUN = /\d+(?:[ -]\d+)*/g;
const DATE = /(?<![\w+.-])(?:(?:19|20)\d{2}([-./])\d{1,2}\1\d{1,2}|\d{1,2}([-./])\d{1,2}\2(?:19|20)\d{2})(?![\w-]|\.\d)/g;
const TIME = /(?<![\w+.:-])\d{1,2}:\d{2}(?::\d{2}(?:[.,]\d+)?)?(?![\w:-])/g;
const PHONE = /(?<![\w+.-])(?:\+\d{1,3}[ .-]?)?(?:\(\d{1,4}\)[ .-]?)?\d{1,4}(?:[ .-]?\d{2,4}){1,5}(?: ?(?:x|ext\.?) ?\d{1,6})?(?![\w-])/gi;
const EXTENSION = / ?(?:x|ext\.?) ?\d{1,6}$/i;
const DATE_LIKE = /^(?:\d{4}[-./]\d{1,2}[-./]\d{1,2}|\d{1,2}[-./]\d{1,2}[-./]\d{2,4})$/;
const STREET_SUFFIXES = [
  "Street", "St", "Avenue", "Ave", "Road", "Rd", "Boulevard", "Blvd", "Lane", "Ln", "Drive", "Dr",
  "Court", "Ct", "Place", "Pl", "Way", "Terrace", "Ter", "Parkway", "Pkwy", "Highway", "Hwy",
  "Circle", "Cir", "Square", "Sq", "Crescent", "Cres", "Alley",
].flatMap((suffix) => [suffix, suffix.toUpperCase()]);
const ADDRESS_GAP = String.raw`(?:[ \t]+|[ \t]*\n[ \t]*)`;
const STREET_WORD = String.raw`(?:[A-Z][\w.'-]*|\d+(?:st|nd|rd|th))`;
const STREET_PARTICLES = String.raw`(?:(?:van|von|der|den|de|du|del|la|le|ter|ten)[ \t]+)`;
const NUMBER_RANGE = String.raw`(?:[-–]\d{1,6}[A-Za-z]?)`;
const CLOUD_DRIVE = String.raw`(?:Google|Shared|My|Team|Cloud|Hard|Flash|USB)[ \t]+Drive\b`;
const NOT_A_DRIVE = String.raw`(?!(?:${NUMBER_RANGE}?,|${NUMBER_RANGE}|(?=[ \t]+${STREET_PARTICLES}))[ \t]+${STREET_PARTICLES}*${CLOUD_DRIVE})`;
const NOT_A_DATE = String.raw`(?<!\b(?:19|20)\d{2}|\b(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]*\.?[ \t]+\d{1,2})`;
const ADDRESS = new RegExp(
  String.raw`(?<![\w-])\d{1,6}[A-Za-z]?${NOT_A_DRIVE}${NUMBER_RANGE}?(?:${NOT_A_DATE},[ \t]+|${ADDRESS_GAP})(?:${STREET_PARTICLES}{0,2}${STREET_WORD}${ADDRESS_GAP}){1,4}(?:${STREET_SUFFIXES.join("|")})\b\.?`,
  "g",
);

const GROUPED_AMOUNT = /^\d{1,3}(?:([ .])\d{3})+(?:[.,]\d{2})?$/;
const PLAIN_AMOUNT = /^[1-9]\d*(?:[.,]\d{2})?$/;
const CENTS = /^,\d{2}(?!\d)/;
const CURRENCY = String.raw`(?:[$€£¥₹₩₦₽₺]|(?<![A-Za-z])(?:R|Rs|kr|CHF|ZAR|USD|EUR|GBP|AUD|CAD|NZD|JPY|CNY|INR|NGN|KES|BWP|NAD))`;
const CURRENCY_BEFORE = new RegExp(`${CURRENCY}[ ]?-?$`);
const CURRENCY_AFTER = new RegExp(`^(?:,\\d{2})?[ ]?${CURRENCY}(?![A-Za-z])`);
const NEXT_AMOUNT = /^ ?(?:[$£¥₹₦]|Rs?(?![A-Za-z])) ?-?\d/;

export function isAmount(text: string, start: number, end: number): boolean {
  const number = text.slice(start, end);
  const after = text.slice(end, end + 8);
  const groups = GROUPED_AMOUNT.exec(number);
  if (groups && (/\d,\d{2}$/.test(number) || CENTS.test(after))) return true;
  if (groups && groups[1] === " " && /\.\d{2}$/.test(number)) return true;
  if (!groups && !PLAIN_AMOUNT.test(number)) return false;
  const unit = CURRENCY_AFTER.test(after) && (groups !== null || !NEXT_AMOUNT.test(after));
  return !number.startsWith("0") && (CURRENCY_BEFORE.test(text.slice(Math.max(0, start - 8), start)) || unit);
}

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

function addressSpans(text: string): Span[] {
  return [...text.matchAll(ADDRESS)].flatMap((match) => {
    const twoLines = match[0].split("\n", 2).join("\n");
    return spans(twoLines, ADDRESS, "address", () => true).map((span) => ({
      ...span,
      start: match.index + span.start,
      end: match.index + span.end,
    }));
  });
}

const MISREAD: Record<string, string> = { o: "[o0]", g: "[gq]", z: "[z27]", ".": "[.,:] ?" };

const foldMisread = (text: string) =>
  text.replace(/[A-Z]/g, (letter) => letter.toLowerCase()).replace(/[.,:] ?/g, ".").replace(/0/g, "o").replace(/q/g, "g").replace(/[27]/g, "z");

function domainsIn(text: string, domains: Map<string, string[]>, longest: number): string[] {
  const found = new Set<string>();
  for (const [run] of foldMisread(text).matchAll(/[a-z0-9.-]+/g)) {
    for (let end = run.indexOf(".", run.indexOf(".") + 1); ; end = run.indexOf(".", end + 1)) {
      const stop = end < 0 ? run.length : end;
      for (let start = Math.max(0, stop - longest); start < stop; start += 1) {
        domains.get(run.slice(start, stop))?.forEach((domain) => found.add(domain));
      }
      if (end < 0) break;
    }
  }
  return [...found];
}

function lostAtSpans(text: string, emails: Span[]): Span[] {
  const domains = new Map<string, string[]>();
  const order = new Map<string, number>();
  for (const { start, end } of emails) {
    const domain = /[@?¿©®€¢]([^@?¿©®€¢]+)$/.exec(text.slice(start, end))?.[1].replace(/ /g, "").toLowerCase() ?? "";
    if (!/^[a-z0-9-]{2,}\.[a-z0-9.-]{2,}$/.test(domain)) continue;
    if (!order.has(domain)) order.set(domain, order.size);
    const folded = foldMisread(domain);
    const same = domains.get(folded);
    if (!same) domains.set(folded, [domain]);
    else if (!same.includes(domain)) same.push(domain);
  }
  const longest = Math.max(0, ...[...domains.keys()].map((domain) => domain.length));
  const found: Span[] = [];
  let offset = 0;
  for (const line of without(text, emails).split("\n")) {
    let left = line;
    const inPageOrder = domainsIn(line, domains, longest).sort((a, b) => (order.get(a) ?? 0) - (order.get(b) ?? 0));
    for (const domain of inPageOrder) {
      const misread = [...domain].map((letter) => MISREAD[letter] ?? letter).join("");
      const pattern = new RegExp(String.raw`${WORD_START}(?:[A-Z]\w*\. )?[A-Z][\w.%+-]+(?<![.-])${misread}(?![\w@-])`, "gi");
      const lost = spans(left, pattern, "email", () => true);
      left = without(left, lost);
      for (const { kind, start, end } of lost) found.push({ kind, start: start + offset, end: end + offset });
    }
    offset += line.length + 1;
  }
  return found;
}

function startOfRun(text: string, end: number, inRun: RegExp): number {
  let start = end;
  while (start > 0 && inRun.test(text[start - 1])) start -= 1;
  return start;
}

function spansAroundAt(text: string): Span[] {
  const found: Span[] = [];
  let done = 0;
  for (let at = text.indexOf("@"); at >= 0; at = text.indexOf("@", Math.max(at + 1, done))) {
    let end = at;
    if (text[at - 1] === " ") end -= 1;
    else while (end > at - 2 && /[:;,(]/.test(text[end - 1] ?? "")) end -= 1;
    const local = startOfRun(text, end, /[\w.%+-]/);
    if (local === end) continue;
    const starts = [Math.max(local, done)];
    if (text[local - 1] === " " && (text[local - 2] === "." || text[local] === ".")) {
      const nameEnd = text[local - 2] === "." ? local - 2 : local - 1;
      for (let start = Math.max(startOfRun(text, nameEnd, /[\w%+-]/), done); start < nameEnd; start += 1) {
        if (!/[a-z]/i.test(text[start]) || /[\w.@/-]/.test(text[start - 1] ?? "")) continue;
        starts.unshift(start);
        break;
      }
    }
    for (const start of starts) {
      EMAIL.lastIndex = start;
      const match = EMAIL.exec(text);
      if (!match) continue;
      done = start + match[0].length;
      found.push({ kind: "email", start, end: done });
      break;
    }
  }
  return found;
}

function emailSpans(text: string): Span[] {
  const found = spansAroundAt(text);
  for (const pattern of MISREAD_AT) found.push(...spans(without(text, found), pattern, "email", () => true));
  return [...found, ...lostAtSpans(text, found)];
}

const PHONE_IN_RUN = new RegExp(
  String.raw`(?<![\w+.-])(?:${[
    String.raw`0\d{2}[ .-]\d{3}[ .-]\d{4}`,
    String.raw`0\d{2}[ .-]\d{4}[ .-]\d{4}`,
    String.raw`0\d{3}[ .-]\d{3}[ .-]\d{4}`,
    String.raw`0\d{4}[ .-]\d{3}[ .-]?\d{3}`,
    String.raw`0\d[ .-]\d{4}[ .-]\d{4}`,
    String.raw`0\d(?:[ .-]\d{2}){4}`,
    String.raw`[2-9]\d{2}(?:-\d{3}-|\.\d{3}\.|[ .-][2-9]\d{2}[ .-])\d{4}`,
    String.raw`\+\d{1,3}(?:[ .-]?\d{2,4}){2,3}`,
    String.raw`\d{10,12}`,
  ].join("|")})(?![\w-])`,
  "g",
);

function phoneSpans(text: string, cards: Span[]): Span[] {
  const isPhone = (match: string) => {
    const digits = digitCount(match.replace(EXTENSION, ""));
    return digits >= 7 && digits <= 15 && !DATE_LIKE.test(match);
  };
  const whole = spans(without(text, cards), PHONE, "phone", isPhone);
  return [...whole, ...spans(without(text, whole), PHONE_IN_RUN, "phone", isPhone)].filter(({ start, end }) => !isAmount(text, start, end));
}

const MAX_CARD_DIGITS = 19;

function isCard(number: string): boolean {
  const digits = digitCount(number);
  return digits >= 13 && digits <= MAX_CARD_DIGITS && luhn(number);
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
      let digits = 0;
      for (let to = from; to < groups.length; to += 1) {
        digits += groups[to].length;
        if (digits > MAX_CARD_DIGITS) break;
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
  let left = "";
  let done = 0;
  for (const { start, end } of [...taken].sort((a, b) => a.start - b.start)) {
    left += text.slice(done, start) + "\n".repeat(end - start);
    done = end;
  }
  return left + text.slice(done);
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
  const emails = emailSpans(text);
  const undated = blank(blank(without(text, emails), DATE), TIME);
  const cards = cardSpans(undated);
  const phones = phoneSpans(undated, cards);
  const addresses = addressSpans(text);
  return [...emails, ...cards, ...phones, ...addresses]
    .sort((a, b) => a.start - b.start)
    .map((span) => ({
      kind: span.kind,
      text: text.slice(span.start, span.end),
      rects: rectsForSpan(index, span.start, span.end),
    }))
    .filter((detail) => detail.rects.length > 0);
}

export interface PrivateFindings {
  blurred: number;
  textError?: string;
  facesError?: string;
}

export interface PrivateReport {
  text: string;
  detail?: string;
}

export function privateReport({ blurred, textError, facesError }: PrivateFindings): PrivateReport {
  if (textError !== undefined && facesError !== undefined) return { text: `Blur private details failed: ${textError}` };
  const count = blurred > 0 ? `Blurred ${blurred} private ${blurred === 1 ? "detail" : "details"}` : null;
  if (textError !== undefined) return { text: `${count ?? "No faces found"}. Text wasn't checked.`, detail: textError };
  if (facesError !== undefined) return { text: `${count ?? "No private text found"}. Faces weren't checked.`, detail: facesError };
  return { text: count ?? "No private details found" };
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

const MARGIN_SHARE = 0.35;
const MARGIN_RANGE = { min: 2, max: 32 };

export function coverMargin(height: number): number {
  return Math.min(MARGIN_RANGE.max, Math.max(MARGIN_RANGE.min, Math.ceil(height * MARGIN_SHARE)));
}

export function padded(rect: Rect, bounds?: { width: number; height: number }): Rect {
  const margin = coverMargin(rect.height);
  let x = rect.x - margin;
  let y = rect.y - margin;
  let right = rect.x + rect.width + margin;
  let bottom = rect.y + rect.height + margin;
  if (bounds) {
    x = Math.max(0, x);
    y = Math.max(0, y);
    right = Math.min(bounds.width, right);
    bottom = Math.min(bounds.height, bottom);
  }
  return { x, y, width: Math.max(0, right - x), height: Math.max(0, bottom - y) };
}

const FACE_SHARE = { blocks: 1 / 6, smooth: 1 / 3 };

export function blursFor(rects: Rect[], style: Pick<Style, "blurMode" | "blurStrength">, bounds?: { width: number; height: number }): BlurShape[] {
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
      pixelSize: Math.max(
        coverStrength(rect.height + coverMargin(rect.height) * 2, style.blurStrength ?? DEFAULT_PIXEL_SIZE, style.blurMode),
        Math.ceil(Math.min(rect.width, rect.height) * (style.blurMode === "blur" ? FACE_SHARE.smooth : FACE_SHARE.blocks)),
      ),
      ...blurModeFields(style.blurMode),
    });
  }
  return shapes;
}
