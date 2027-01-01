import { clipLength, clipStarts, isGap, type Clip } from "./clips";

export type CaptionLook = "box" | "outline" | "plain";
export type CaptionSize = "small" | "medium" | "large";
export type CaptionPosition = "bottom" | "top";

export interface CaptionStyle {
  look: CaptionLook;
  size: CaptionSize;
  position: CaptionPosition;
}

export interface Spoken {
  text: string;
  startMs: number;
  endMs: number;
}

export interface Cue {
  id: string;
  source?: string;
  startMs: number;
  endMs: number;
  text: string;
  spoken?: Spoken;
}

export interface Captions {
  burnIn: boolean;
  cues: Cue[];
  style?: CaptionStyle;
}

export interface TranscriptWord {
  text: string;
  startMs: number;
  endMs: number;
}
export interface TranscriptSegment {
  startMs: number;
  endMs: number;
  text: string;
  words: TranscriptWord[];
}
export interface Transcript {
  version: number;
  model: string;
  language: string | null;
  segments: TranscriptSegment[];
}

export const DEFAULT_CAPTION_STYLE: CaptionStyle = { look: "box", size: "medium", position: "bottom" };
export const MAX_LINE_CHARS = 42;
export const MAX_CUE_LINES = 2;
export const MAX_CUE_MS = 6000;
export const MIN_CUE_MS = 300;
export const CUE_PAUSE_MS = 200;
export const DEFAULT_CUE_MS = 2000;

const LOOKS: CaptionLook[] = ["box", "outline", "plain"];
const SIZES: CaptionSize[] = ["small", "medium", "large"];
const POSITIONS: CaptionPosition[] = ["bottom", "top"];

const isNum = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);
const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

let nextCueId = 0;
export function newCueId(): string {
  nextCueId += 1;
  return `c${Date.now().toString(36)}${nextCueId.toString(36)}`;
}

export const emptyCaptions = (): Captions => ({ burnIn: true, cues: [] });

export const styleOf = (captions: Captions | undefined): CaptionStyle => captions?.style ?? DEFAULT_CAPTION_STYLE;

const isDefaultStyle = (style: CaptionStyle) =>
  style.look === DEFAULT_CAPTION_STYLE.look && style.size === DEFAULT_CAPTION_STYLE.size && style.position === DEFAULT_CAPTION_STYLE.position;

export function withStyle(captions: Captions, change: Partial<CaptionStyle>): Captions {
  const style = { ...styleOf(captions), ...change };
  const rest = { ...captions };
  delete rest.style;
  return isDefaultStyle(style) ? rest : { ...rest, style };
}

export const CAPTION_LOOKS: { value: CaptionLook; label: string }[] = [
  { value: "box", label: "Box" },
  { value: "outline", label: "Outline" },
  { value: "plain", label: "Plain" },
];
export const CAPTION_SIZES: { value: CaptionSize; label: string }[] = [
  { value: "small", label: "Small" },
  { value: "medium", label: "Medium" },
  { value: "large", label: "Large" },
];
export const CAPTION_POSITIONS: { value: CaptionPosition; label: string }[] = [
  { value: "bottom", label: "Bottom" },
  { value: "top", label: "Top" },
];

function parseStyle(value: unknown): CaptionStyle | undefined {
  if (!value || typeof value !== "object") return undefined;
  const style = value as Record<string, unknown>;
  const pick = <T extends string>(list: T[], at: unknown, fallback: T): T => (list.includes(at as T) ? (at as T) : fallback);
  return {
    look: pick(LOOKS, style.look, DEFAULT_CAPTION_STYLE.look),
    size: pick(SIZES, style.size, DEFAULT_CAPTION_STYLE.size),
    position: pick(POSITIONS, style.position, DEFAULT_CAPTION_STYLE.position),
  };
}

function parseSpoken(value: unknown): Spoken | undefined {
  if (!value || typeof value !== "object") return undefined;
  const { text, startMs, endMs } = value as Record<string, unknown>;
  if (typeof text !== "string" || !text.trim() || !isNum(startMs) || !isNum(endMs) || endMs <= startMs) return undefined;
  return { text, startMs, endMs };
}

export function parseCaptions(value: unknown): Captions | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const doc = value as Record<string, unknown>;
  const cues: Cue[] = [];
  for (const entry of Array.isArray(doc.cues) ? doc.cues : []) {
    if (!entry || typeof entry !== "object") continue;
    const cue = entry as Record<string, unknown>;
    if (!isNum(cue.startMs) || !isNum(cue.endMs) || typeof cue.text !== "string" || cue.startMs < 0 || cue.endMs <= cue.startMs) continue;
    const spoken = parseSpoken(cue.spoken);
    cues.push({
      id: typeof cue.id === "string" && cue.id ? cue.id : newCueId(),
      ...(typeof cue.source === "string" && cue.source ? { source: cue.source } : {}),
      startMs: Math.round(cue.startMs),
      endMs: Math.round(cue.endMs),
      text: cue.text,
      ...(spoken ? { spoken } : {}),
    });
  }
  const style = parseStyle(doc.style);
  return { burnIn: doc.burnIn !== false, cues: sortCues(cues), ...(style ? { style } : {}) };
}

export const sortCues = (cues: Cue[]) => [...cues].sort((a, b) => a.startMs - b.startMs || (a.source ?? "").localeCompare(b.source ?? ""));

export function serializeCaptions(captions: Captions | undefined): Captions | undefined {
  if (!captions || (captions.cues.length === 0 && captions.burnIn && !captions.style)) return undefined;
  return {
    burnIn: captions.burnIn,
    cues: captions.cues.map((cue) => ({
      id: cue.id,
      ...(cue.source ? { source: cue.source } : {}),
      startMs: Math.round(cue.startMs),
      endMs: Math.round(cue.endMs),
      text: cue.text,
      ...(cue.spoken ? { spoken: cue.spoken } : {}),
    })),
    ...(captions.style ? { style: { ...captions.style } } : {}),
  };
}

export function wrapLines(text: string, maxChars = MAX_LINE_CHARS, maxLines = MAX_CUE_LINES): string[] | null {
  const lines: string[] = [];
  for (const word of text.split(/\s+/).filter(Boolean).flatMap((each) => chunks(each, maxChars))) {
    const last = lines[lines.length - 1];
    if (last !== undefined && graphemes(last).length + 1 + graphemes(word).length <= maxChars) lines[lines.length - 1] = `${last} ${word}`;
    else lines.push(word);
  }
  return lines.length <= maxLines ? lines : null;
}

interface GraphemeSegmenter {
  segment(text: string): Iterable<{ segment: string }>;
}
const segmenter: GraphemeSegmenter | null = (() => {
  const Segmenter = (Intl as unknown as { Segmenter?: new (locale: undefined, options: { granularity: "grapheme" }) => GraphemeSegmenter }).Segmenter;
  return Segmenter ? new Segmenter(undefined, { granularity: "grapheme" }) : null;
})();

export function graphemes(text: string): string[] {
  return segmenter ? Array.from(segmenter.segment(text), (each) => each.segment) : Array.from(text);
}

function chunks(word: string, size: number): string[] {
  const chars = graphemes(word);
  if (chars.length <= size) return [word];
  const pieces: string[] = [];
  for (let at = 0; at < chars.length; at += size) pieces.push(chars.slice(at, at + size).join(""));
  return pieces;
}


export function cuesFromTranscript(
  transcript: Transcript,
  source: string,
  own: string,
  makeId: () => string = newCueId,
  lengthMs: number = Number.POSITIVE_INFINITY,
): Cue[] {
  const tag = source === own ? {} : { source };
  const spokenCue = (id: string, startMs: number, endMs: number, text: string): Cue => ({ id, ...tag, startMs, endMs, text, spoken: { text, startMs, endMs } });
  const cues: Cue[] = [];
  for (const segment of transcript.segments) {
    const segmentStart = Math.max(0, segment.startMs);
    const segmentEnd = Math.min(segment.endMs, lengthMs);
    if (!(segmentEnd > segmentStart)) continue;
    const words: Piece[] = wholeLetters(timedWords(segment, segmentStart, segmentEnd).flatMap(piecesOf));
    const made: Cue[] = [];
    let group: Piece[] = [];
    const flush = () => {
      const text = joinPieces(group);
      if (!text) {
        group = [];
        return;
      }
      const startMs = Math.round(group[0].startMs);
      const endMs = Math.min(Math.round(group[group.length - 1].endMs), startMs + MAX_CUE_MS);
      const last = made[made.length - 1];
      if (endMs > startMs) made.push(spokenCue(makeId(), startMs, endMs, text));
      else if (last) made[made.length - 1] = spokenCue(last.id, last.startMs, Math.max(last.endMs, endMs), joinText(last.text, text));
      else return;
      group = [];
    };
    for (const word of words) {
      if (group.length > 0) {
        const text = joinPieces([...group, word]);
        const pause = word.startMs - group[group.length - 1].endMs >= CUE_PAUSE_MS;
        if (pause || wrapLines(text) === null || word.endMs - group[0].startMs > MAX_CUE_MS) flush();
      }
      group.push(word);
    }
    if (group.length > 0) flush();
    cues.push(...made);
  }
  return sortCues(cues);
}

interface Piece extends TranscriptWord {
  glued: boolean;
}

const UNSPACED = /[\u0E00-\u109F\u1780-\u17FF\u3000-\u30FF\u3400-\u9FFF\uF900-\uFAFF\uFF00-\uFFEF\u{20000}-\u{2FFFF}]/u;
const WIDE_PUNCTUATION = /[\u3001-\u3004\u3008-\u3020\u3030\u30FB\uFF01-\uFF0F\uFF1A-\uFF20\uFF3B-\uFF40\uFF5B-\uFF65]/u;

function piecesOf(word: TranscriptWord): Piece[] {
  const text = word.text.trim();
  const chars = graphemes(text);
  if (!UNSPACED.test(text) && chars.length <= MAX_LINE_CHARS) return [{ ...word, text, glued: false }];
  const step = (word.endMs - word.startMs) / Math.max(1, chars.length);
  return chars.map((char, index) => ({
    text: char,
    startMs: word.startMs + step * index,
    endMs: word.startMs + step * (index + 1),
    glued: index > 0,
  }));
}

function wholeLetters(pieces: Piece[]): Piece[] {
  const whole: Piece[] = [];
  for (const piece of pieces) {
    const last = whole[whole.length - 1];
    const belongs = last && runsOn(last.text, piece.text) && graphemes(last.text + piece.text).length === graphemes(last.text).length;
    if (belongs) whole[whole.length - 1] = { ...last, text: last.text + piece.text, endMs: piece.endMs };
    else whole.push(piece);
  }
  return whole;
}

const joinPieces = (pieces: Piece[]) =>
  pieces
    .filter((piece) => piece.text)
    .reduce((text, piece) => (text === "" ? piece.text : piece.glued || runsOn(text, piece.text) ? text + piece.text : `${text} ${piece.text}`), "");

const PLAIN_PUNCTUATION = /[,.!?:;]/;
const WIDE_SCRIPT = /[\u3000-\u30FF\u3400-\u9FFF\uF900-\uFAFF\u{20000}-\u{2FFFF}]/u;

const runsOn = (text: string, next: string) => {
  const [beforeLast = "", before = ""] = ["", ...Array.from(text)].slice(-2);
  const after = Array.from(next)[0] ?? "";
  if (WIDE_SCRIPT.test(before) && PLAIN_PUNCTUATION.test(after)) return true;
  if (WIDE_SCRIPT.test(beforeLast) && PLAIN_PUNCTUATION.test(before) && WIDE_SCRIPT.test(after)) return true;
  return (UNSPACED.test(before) && UNSPACED.test(after)) || WIDE_PUNCTUATION.test(before) || WIDE_PUNCTUATION.test(after);
};

const joinText = (text: string, next: string) => (runsOn(text, next) ? text + next : `${text} ${next}`);

function timedWords(segment: TranscriptSegment, startMs: number, endMs: number): TranscriptWord[] {
  const given = segment.words.length > 0 ? segment.words : segment.text.split(/\s+/).map((text) => ({ text, startMs, endMs: startMs }));
  let floor = startMs;
  const words = given
    .map((word) => ({ text: word.text.trim(), at: word.startMs, end: word.endMs }))
    .filter((word) => word.text)
    .map((word) => {
      floor = clamp(word.at, floor, endMs);
      return { text: word.text, at: floor, own: word.end as number | null, weight: Math.max(1, Array.from(word.text).length) };
    });
  const spread = (run: typeof words, at: number, until: number) => {
    const total = run.reduce((sum, word) => sum + word.weight, 0);
    let before = 0;
    for (const word of run) {
      word.at = at + ((until - at) * before) / total;
      word.own = null;
      before += word.weight;
    }
  };
  const runs: (typeof words)[] = [];
  for (const word of words) {
    const run = runs[runs.length - 1];
    if (run && run[0].at === word.at) run.push(word);
    else runs.push([word]);
  }
  if (Math.max(0, ...runs.map((run) => run.length)) * 2 > words.length) spread(words, startMs, endMs);
  else runs.forEach((run, index) => run.length > 1 && spread(run, run[0].at, runs[index + 1]?.[0].at ?? endMs));
  const placed: TranscriptWord[] = [];
  let carried = "";
  words.forEach((word, index) => {
    const next = words[index + 1]?.at ?? endMs;
    const end = word.own !== null && word.own > word.at ? Math.min(next, word.own) : next;
    const last = placed[placed.length - 1];
    if (end > word.at) {
      placed.push({ text: carried ? joinText(carried, word.text) : word.text, startMs: word.at, endMs: end });
      carried = "";
    } else if (last) last.text = joinText(last.text, word.text);
    else carried = carried ? joinText(carried, word.text) : word.text;
  });
  return placed;
}

export function withSpoken(cues: Cue[], transcribed: Cue[]): Cue[] {
  return cues.map((cue) => {
    if (cue.spoken) return cue;
    const same = transcribed.filter((each) => each.source === cue.source);
    const found =
      same.find((each) => each.startMs === cue.startMs && each.endMs === cue.endMs) ??
      same.find((each) => each.text === cue.text && each.startMs < cue.endMs && each.endMs > cue.startMs);
    return found?.spoken ? { ...cue, spoken: found.spoken } : cue;
  });
}

export interface Span {
  startMs: number;
  endMs: number;
}

const letters = (text: string) => Array.from(text.replace(/\s+/g, "").toLowerCase());

function placesIn(said: string[], shown: string[]): number[] {
  const common = Array.from({ length: said.length + 1 }, () => new Array<number>(shown.length + 1).fill(0));
  for (let i = said.length - 1; i >= 0; i--) {
    for (let j = shown.length - 1; j >= 0; j--) {
      common[i][j] = said[i] === shown[j] ? common[i + 1][j + 1] + 1 : Math.max(common[i + 1][j], common[i][j + 1]);
    }
  }
  const places: number[] = [];
  let placed = 0;
  const placeUpTo = (j: number, until: number) => {
    const from = places.length;
    for (let at = from; at < j; at++) places.push(placed + ((until - placed) * (at - from + 0.5)) / (j - from));
  };
  let i = 0;
  let j = 0;
  while (i < said.length && j < shown.length) {
    if (said[i] === shown[j]) {
      placeUpTo(j, i);
      places.push(i + 0.5);
      i += 1;
      j += 1;
      placed = i;
    } else if (common[i + 1][j] >= common[i][j + 1]) i += 1;
    else j += 1;
  }
  placeUpTo(shown.length, said.length);
  return places;
}

export function shownText(cue: Cue, heard: Span | null): string {
  const { spoken, text } = cue;
  if (!spoken || !heard || (cue.startMs >= heard.startMs && cue.endMs <= heard.endMs)) return text;
  const said = letters(spoken.text);
  const places = placesIn(said, letters(text));
  let count = 0;
  let from = text.length;
  let to = 0;
  for (const match of text.matchAll(/\S+/g)) {
    let at = match.index;
    for (const word of UNSPACED.test(match[0]) ? graphemes(match[0]) : [match[0]]) {
      const next = count + letters(word).length;
      const middle = (places[count] + places[next - 1]) / 2 / said.length;
      const ms = clamp(spoken.startMs + (spoken.endMs - spoken.startMs) * middle, cue.startMs, cue.endMs - 1);
      if (ms >= heard.startMs && ms < heard.endMs) {
        from = Math.min(from, at);
        to = at + word.length;
      }
      count = next;
      at += word.length;
    }
  }
  return text.slice(from, to);
}

function heardAround(clips: Clip[], index: number): Span {
  const playsOn = (a?: Clip, b?: Clip) => a !== undefined && b !== undefined && !isGap(a) && !isGap(b) && a.source === b.source && a.endMs === b.startMs;
  let first = index;
  let last = index;
  while (playsOn(clips[first - 1], clips[first])) first -= 1;
  while (playsOn(clips[last], clips[last + 1])) last += 1;
  return { startMs: clips[first].startMs, endMs: clips[last].endMs };
}

export interface CueShowing {
  cue: Cue;
  heard: Span | null;
  index: number;
  key: string;
  startMs: number;
  endMs: number;
}

export const cueOnSource = (cue: Cue, source: string, own: string) => (cue.source ?? own) === source;

export function cueShowings(cues: Cue[], clips: Clip[], own: string, joined: boolean): CueShowing[] {
  if (!joined) {
    const heard = clips.length > 0 ? heardAround(clips, 0) : null;
    return cues.filter((cue) => cueOnSource(cue, own, own)).map((cue) => ({ cue, heard, index: 0, key: cue.id, startMs: cue.startMs, endMs: cue.endMs }));
  }
  const starts = clipStarts(clips);
  const shown: CueShowing[] = [];
  clips.forEach((clip, index) => {
    if (isGap(clip)) return;
    const heard = heardAround(clips, index);
    for (const cue of cues) {
      if (!cueOnSource(cue, clip.source, own) || cue.endMs <= clip.startMs || cue.startMs >= clip.endMs) continue;
      const offset = starts[index] - clip.startMs;
      shown.push({
        cue,
        heard,
        index,
        key: `${cue.id}@${clip.id}`,
        startMs: Math.max(starts[index], cue.startMs + offset),
        endMs: Math.min(starts[index] + clipLength(clip), cue.endMs + offset),
      });
    }
  });
  return shown.sort((a, b) => a.startMs - b.startMs);
}

export const showingAt = (showings: CueShowing[], ms: number) => showings.find((each) => ms >= each.startMs && ms < each.endMs) ?? null;

export interface SubtitleCue {
  startMs: number;
  endMs: number;
  text: string;
}

export function subtitleLines(text: string): string[] {
  return text
    .split("\n")
    .map((part) => part.trim())
    .filter(Boolean)
    .flatMap((part) => wrapFitting(part, MAX_LINE_CHARS, () => true));
}

export function subtitleCues(cues: Cue[], clips: Clip[], own: string): SubtitleCue[] {
  const out: (SubtitleCue & { id: string })[] = [];
  for (const { cue, heard, startMs, endMs } of cueShowings(cues, clips, own, true)) {
    const text = subtitleLines(shownText(cue, heard)).join("\n");
    if (!text || endMs <= startMs) continue;
    const joined = out.find((each) => each.id === cue.id && each.text === text && each.endMs === Math.round(startMs));
    if (joined) joined.endMs = Math.round(endMs);
    else out.push({ id: cue.id, startMs: Math.round(startMs), endMs: Math.round(endMs), text });
  }
  return out.map(({ startMs, endMs, text }) => ({ startMs, endMs, text }));
}

export function tagCue(cue: Cue, source: string, own: string): Cue {
  const rest = { ...cue };
  delete rest.source;
  return source === own ? rest : { ...rest, source };
}

export const replaceCue = (cues: Cue[], cue: Cue) => sortCues(cues.map((each) => (each.id === cue.id ? cue : each)));

export const removeCue = (cues: Cue[], id: string) => cues.filter((cue) => cue.id !== id);

export function moveCueWithin(cue: Cue, startMs: number, low: number, high: number): Cue {
  const length = cue.endMs - cue.startMs;
  const start = Math.round(clamp(startMs, low, Math.max(low, high - length)));
  return { ...cue, startMs: start, endMs: start + length };
}

export function resizeCueWithin(cue: Cue, edge: "start" | "end", ms: number, low: number, high: number): Cue {
  return edge === "start"
    ? { ...cue, startMs: Math.round(clamp(ms, low, cue.endMs - MIN_CUE_MS)) }
    : { ...cue, endMs: Math.round(clamp(ms, cue.startMs + MIN_CUE_MS, high)) };
}

const SIZE_SHARE: Record<CaptionSize, number> = { small: 0.04, medium: 0.055, large: 0.075 };
const WIDTH_SHARE = 9 / 16;
const MIN_FONT_SHARE = 0.6;
const FONT_STEP = 0.9;
const MAX_BOX_SHARE = 0.9;
const MARGIN_SHARE = 0.05;

export interface CueBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

interface Measure {
  measureText(text: string): { width: number };
  font: string;
}

const cueFontPx = (style: CaptionStyle, width: number, height: number) => Math.max(8, Math.round(Math.min(height, width * WIDTH_SHARE) * SIZE_SHARE[style.size]));

export const cueFont = (style: CaptionStyle, width: number, height: number, fontPx = cueFontPx(style, width, height)) =>
  `600 ${fontPx}px system-ui, -apple-system, "Segoe UI", sans-serif`;

export interface CueLayout {
  lines: string[];
  fontPx: number;
}

export function fitCueLines(text: string, style: CaptionStyle, width: number, height: number, measure: Measure): CueLayout {
  const paragraphs = text
    .split("\n")
    .map((part) => part.trim())
    .filter(Boolean);
  const largest = cueFontPx(style, width, height);
  const smallest = Math.max(8, Math.round(largest * MIN_FONT_SHARE));
  const most = Math.max(MAX_CUE_LINES, paragraphs.length);
  let fontPx = largest;
  for (;;) {
    const lines = linesAt(paragraphs, fontPx, width, measure, style, height);
    if (lines.length <= most || fontPx <= smallest) return { lines, fontPx };
    fontPx = Math.max(smallest, Math.floor(fontPx * FONT_STEP));
  }
}

function linesAt(paragraphs: string[], fontPx: number, width: number, measure: Measure, style: CaptionStyle, height: number): string[] {
  measure.font = cueFont(style, width, height, fontPx);
  const room = Math.max(1, width * MAX_BOX_SHARE - Math.round(fontPx * 0.4) * 2);
  const fits = (line: string) => (Number(measure.measureText(line).width) || 0) <= room;
  return paragraphs.flatMap((paragraph) => {
    const greedy = wrapFitting(paragraph, MAX_LINE_CHARS, fits);
    if (greedy.length <= 1) return greedy;
    const total = graphemes(paragraph).length;
    for (let limit = Math.ceil(total / greedy.length); limit < MAX_LINE_CHARS; limit++) {
      const lines = wrapFitting(paragraph, limit, fits);
      if (lines.length <= greedy.length) return lines;
    }
    return greedy;
  });
}

function wrapFitting(text: string, maxChars: number, fits: (line: string) => boolean): string[] {
  const pieces = (word: string): string[] => {
    const chars = graphemes(word);
    if (chars.length <= maxChars && fits(word)) return [word];
    const out: string[] = [];
    let part: string[] = [];
    for (const char of chars) {
      if (part.length > 0 && (part.length >= maxChars || !fits(part.join("") + char))) {
        out.push(part.join(""));
        part = [char];
      } else part.push(char);
    }
    return part.length > 0 ? [...out, part.join("")] : out;
  };
  const lines: string[] = [];
  for (const word of text.split(/\s+/).filter(Boolean).flatMap(pieces)) {
    const last = lines[lines.length - 1];
    const joined = `${last} ${word}`;
    if (last !== undefined && graphemes(joined).length <= maxChars && fits(joined)) lines[lines.length - 1] = joined;
    else lines.push(word);
  }
  return lines;
}

export function cueBox(
  lines: string[],
  style: CaptionStyle,
  width: number,
  height: number,
  measure: Measure,
  fontPx = cueFontPx(style, width, height),
): CueBox & { fontPx: number; padding: number; lineHeight: number } {
  measure.font = cueFont(style, width, height, fontPx);
  const padding = Math.round(fontPx * 0.4);
  const lineHeight = Math.round(fontPx * 1.25);
  const textWidth = Math.max(0, ...lines.map((line) => Number(measure.measureText(line).width) || 0));
  const boxWidth = Math.min(width, Math.ceil(textWidth + padding * 2));
  const boxHeight = Math.min(height, lineHeight * lines.length + padding * 2);
  const margin = Math.round(height * MARGIN_SHARE);
  const x = Math.max(0, Math.round((width - boxWidth) / 2));
  const y = style.position === "top" ? Math.min(margin, height - boxHeight) : Math.max(0, height - margin - boxHeight);
  return { x, y, width: Math.max(1, boxWidth), height: Math.max(1, boxHeight), fontPx, padding, lineHeight };
}

export function paintCue(text: string, style: CaptionStyle, width: number, height: number, canvas: HTMLCanvasElement): CueBox | null {
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  const { lines, fontPx } = fitCueLines(text, style, width, height, ctx);
  if (lines.length === 0) return null;
  const box = cueBox(lines, style, width, height, ctx, fontPx);
  canvas.width = box.width;
  canvas.height = box.height;
  ctx.clearRect(0, 0, box.width, box.height);
  if (style.look === "box") {
    ctx.fillStyle = "rgba(0, 0, 0, 0.72)";
    ctx.fillRect(0, 0, box.width, box.height);
  }
  ctx.font = cueFont(style, width, height, fontPx);
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.lineJoin = "round";
  lines.forEach((line, row) => {
    const y = box.padding + box.lineHeight * row + box.lineHeight / 2;
    if (style.look === "outline") {
      ctx.lineWidth = Math.max(2, box.fontPx / 6);
      ctx.strokeStyle = "#000";
      ctx.strokeText(line, box.width / 2, y);
    }
    if (style.look === "plain") {
      ctx.shadowColor = "rgba(0, 0, 0, 0.8)";
      ctx.shadowBlur = Math.max(2, box.fontPx / 8);
    }
    ctx.fillStyle = "#fff";
    ctx.fillText(line, box.width / 2, y);
    ctx.shadowBlur = 0;
  });
  return { x: box.x, y: box.y, width: box.width, height: box.height };
}

export const cueLabel = (cue: Cue) => (cue.text.trim() ? cue.text.trim() : "Empty caption");

export async function cuePng(text: string, style: CaptionStyle, width: number, height: number): Promise<{ box: CueBox; png: Uint8Array } | null> {
  const canvas = document.createElement("canvas");
  canvas.style.position = "fixed";
  canvas.style.visibility = "hidden";
  document.body.append(canvas);
  let box: CueBox | null;
  try {
    box = paintCue(text, style, width, height, canvas);
  } finally {
    canvas.remove();
  }
  if (!box) return null;
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  if (!blob) throw new Error("could not draw a caption");
  return { box, png: new Uint8Array(await blob.arrayBuffer()) };
}
