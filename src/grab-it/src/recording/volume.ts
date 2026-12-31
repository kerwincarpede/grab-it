export interface Sound {
  volume?: number;
  muted?: boolean;
}

export const FULL_VOLUME = 100;

export const volumeOf = (sound: Sound) => sound.volume ?? FULL_VOLUME;

export function withSound<T extends Sound>(target: T, change: Sound): T {
  const next = { ...target, ...change };
  if (next.volume !== undefined) next.volume = Math.round(Math.min(FULL_VOLUME, Math.max(0, next.volume)));
  if (volumeOf(next) === FULL_VOLUME) delete next.volume;
  if (!next.muted) delete next.muted;
  return next;
}

export function soundFields(sound: Sound): Sound {
  const { volume, muted } = withSound<Sound>({}, sound);
  return { ...(volume !== undefined ? { volume } : {}), ...(muted ? { muted } : {}) };
}

export function parseSound(value: Record<string, unknown>): Sound {
  const { volume, muted } = value;
  return soundFields({
    ...(typeof volume === "number" && Number.isFinite(volume) ? { volume } : {}),
    muted: muted === true,
  });
}

export function gainOf(...sounds: Sound[]): number {
  if (sounds.some((sound) => sound.muted)) return 0;
  return sounds.reduce((gain, sound) => (gain * volumeOf(sound)) / FULL_VOLUME, 1);
}

export function heardLevel(track: Sound, clip: Sound): { gain: number; label: string | null } {
  const gain = gainOf(track, clip);
  if (clip.muted) return { gain, label: "Muted" };
  return { gain, label: track.muted || gain === 1 ? null : `${Math.round(gain * FULL_VOLUME)}%` };
}

const isSet = (sound: Sound) => sound.muted === true || volumeOf(sound) !== FULL_VOLUME;

export function hasVolumes(tracks: readonly (Sound & { clips: readonly Sound[]; hidden?: readonly Sound[] })[]): boolean {
  return tracks.some((track) => [track, ...track.clips, ...(track.hidden ?? [])].some(isSet));
}
