export const SEEK_S = 0.15;
const FAR_S = 0.03;
const NEAR_S = 0.01;
const NUDGE = 0.03;
const SEEK_REST_MS = 1000;
const RATE_REST_MS = 250;

export interface SoundNow {
  driftS: number;
  rate: number;
  jumped: boolean;
  sinceSeekMs: number;
  sinceRateMs: number;
}

export function soundStep({ driftS, rate, jumped, sinceSeekMs, sinceRateMs }: SoundNow): "seek" | number {
  const off = Math.abs(driftS);
  if (off > SEEK_S && (jumped || sinceSeekMs >= SEEK_REST_MS)) return "seek";
  if (sinceRateMs < RATE_REST_MS) return rate;
  if (off <= (rate === 1 ? FAR_S : NEAR_S)) return 1;
  return driftS > 0 ? 1 - NUDGE : 1 + NUDGE;
}
