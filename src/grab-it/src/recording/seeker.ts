export type Player = Pick<HTMLVideoElement, "currentTime" | "seeking" | "paused">;

const SETTLED_S = 0.1;
const STUCK_MS = 1000;
const MAX_RETRIES = 2;

export class Seeker {
  private player: Player | null = null;
  private target: number | null = null;
  private asked = 0;
  private askedAt = 0;
  private retries = 0;

  constructor(private readonly now: () => number = () => performance.now()) {}

  seek(player: Player, seconds: number): void {
    const waiting = player === this.player && this.target !== null && player.seeking && this.now() - this.askedAt < STUCK_MS;
    this.player = player;
    this.target = seconds;
    this.retries = 0;
    if (!waiting) this.ask(player, seconds);
  }

  settled(player: Player): void {
    if (player !== this.player || this.target === null) return;
    const { target } = this;
    if (this.asked !== target) {
      this.ask(player, target);
    } else if (player.paused && Math.abs(player.currentTime - target) > SETTLED_S && this.retries < MAX_RETRIES) {
      this.retries += 1;
      this.ask(player, target);
    } else {
      this.target = null;
    }
  }

  timeOf(player: Player): number {
    return player === this.player && this.target !== null ? this.target : player.currentTime;
  }

  private ask(player: Player, seconds: number): void {
    this.asked = seconds;
    this.askedAt = this.now();
    try {
      player.currentTime = seconds;
    } catch (err) {
      this.target = null;
      throw err;
    }
    if (!player.seeking) this.target = null;
  }
}
