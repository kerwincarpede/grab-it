export interface Filmstrip {
  url: string;
  count: number;
}

export interface FilmTile {
  x: number;
  width: number;
  frame: number;
}

export interface FilmClip {
  atMs: number;
  startMs: number;
  endMs: number;
  sourceMs: number;
}

export interface FilmView {
  startMs: number;
  endMs: number;
  width: number;
}

const MIN_TILE_PX = 24;

export function filmTiles(clip: FilmClip, count: number, tilePx: number, view: FilmView): FilmTile[] {
  const span = view.endMs - view.startMs;
  const lengthMs = clip.endMs - clip.startMs;
  if (count <= 0 || clip.sourceMs <= 0 || span <= 0 || view.width <= 0 || lengthMs <= 0) return [];
  const pxPerMs = view.width / span;
  const wide = Math.max(MIN_TILE_PX, tilePx);
  const lengthPx = lengthMs * pxPerMs;
  const fromPx = Math.max(0, (view.startMs - clip.atMs) * pxPerMs);
  const toPx = Math.min(lengthPx, (view.endMs - clip.atMs) * pxPerMs);
  const tiles: FilmTile[] = [];
  for (let index = Math.floor(fromPx / wide); index * wide < toPx; index++) {
    const x = index * wide;
    const middleMs = clip.startMs + Math.min(lengthMs, (x + wide / 2) / pxPerMs);
    tiles.push({ x, width: wide, frame: Math.min(count - 1, Math.max(0, Math.floor((middleMs / clip.sourceMs) * count))) });
  }
  return tiles;
}

export const sourceName = (source: string) => source.replace(/^.*\//, "").replace(/\.mp4$/i, "");

const LABEL_ROOM_PX = 72;

export function hiddenEnds(atMs: number, lengthMs: number, view: FilmView | null): { start: number; end: number } {
  if (!view || view.endMs <= view.startMs) return { start: 0, end: 0 };
  const pxPerMs = view.width / (view.endMs - view.startMs);
  const room = lengthMs * pxPerMs - LABEL_ROOM_PX;
  const hidden = (ms: number) => Math.round(Math.max(0, Math.min(ms * pxPerMs, room)));
  return { start: hidden(view.startMs - atMs), end: hidden(atMs + lengthMs - view.endMs) };
}

export const hiddenPx = (atMs: number, lengthMs: number, view: FilmView | null): number => hiddenEnds(atMs, lengthMs, view).start;
