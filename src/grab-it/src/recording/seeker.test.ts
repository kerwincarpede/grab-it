import { describe, expect, it } from "vitest";
import { Seeker } from "./seeker";

function slowPlayer() {
  const asked: number[] = [];
  let shown = 0;
  const player = {
    seeking: false,
    paused: true,
    get currentTime() {
      return shown;
    },
    set currentTime(seconds: number) {
      asked.push(seconds);
      player.seeking = true;
    },
    land(seconds = asked[asked.length - 1]) {
      shown = seconds;
      player.seeking = false;
    },
  };
  return { player, asked };
}

describe("Seeker", () => {
  it("keeps one seek going, then goes to the last place asked for", () => {
    const { player, asked } = slowPlayer();
    const seeker = new Seeker(() => 0);
    seeker.seek(player, 1);
    seeker.seek(player, 2);
    seeker.seek(player, 3);
    expect(asked).toEqual([1]);
    expect(seeker.timeOf(player)).toBe(3);
    player.land();
    seeker.settled(player);
    expect(asked).toEqual([1, 3]);
    player.land();
    seeker.settled(player);
    expect(asked).toEqual([1, 3]);
    expect(seeker.timeOf(player)).toBe(3);
    player.land(3.5);
    expect(seeker.timeOf(player)).toBe(3.5);
  });

  it("asks again, twice at most, when the player stops short of the place", () => {
    const { player, asked } = slowPlayer();
    const seeker = new Seeker(() => 0);
    seeker.seek(player, 5);
    for (let tries = 0; tries < 4; tries++) {
      player.land(0);
      seeker.settled(player);
    }
    expect(asked).toEqual([5, 5, 5]);
    expect(seeker.timeOf(player)).toBe(0);
  });

  it("leaves a playing video alone once it has moved past the place", () => {
    const { player, asked } = slowPlayer();
    const seeker = new Seeker(() => 0);
    seeker.seek(player, 5);
    player.paused = false;
    player.land(5.4);
    seeker.settled(player);
    expect(asked).toEqual([5]);
  });

  it("does not wait on a seek that never lands", () => {
    const { player, asked } = slowPlayer();
    let now = 0;
    const seeker = new Seeker(() => now);
    seeker.seek(player, 1);
    now = 999;
    seeker.seek(player, 2);
    expect(asked).toEqual([1]);
    now = 1000;
    seeker.seek(player, 3);
    expect(asked).toEqual([1, 3]);
  });

  it("turns to another video at once, and ignores the one it left", () => {
    const first = slowPlayer();
    const second = slowPlayer();
    const seeker = new Seeker(() => 0);
    seeker.seek(first.player, 1);
    seeker.seek(second.player, 4);
    expect(second.asked).toEqual([4]);
    first.player.land(0);
    seeker.settled(first.player);
    expect(first.asked).toEqual([1]);
    expect(seeker.timeOf(first.player)).toBe(0);
  });

  it("forgets a place the player refuses", () => {
    const player = {
      seeking: false,
      paused: true,
      get currentTime() {
        return 0;
      },
      set currentTime(_: number) {
        throw new Error("not loaded");
      },
    };
    const seeker = new Seeker();
    expect(() => seeker.seek(player, 1)).toThrow("not loaded");
    expect(seeker.timeOf(player)).toBe(0);
  });
});
