import { describe, expect, it } from "vitest";
import { guideBox, nextGuideSpot, showsGuide, type GuideRoom } from "./guidePlace";

const room: GuideRoom = {
  view: { width: 1000, height: 800 },
  size: { width: 400, height: 110 },
  top: 80,
  bottom: 24,
};

describe("nextGuideSpot", () => {
  it("stays put while nothing is held, but never inside nothing", () => {
    expect(nextGuideSpot("bottom", null, room)).toBe("bottom");
    expect(nextGuideSpot("top", null, room)).toBe("top");
    expect(nextGuideSpot("inside", null, room)).toBe("bottom");
  });

  it("stays put while the held area is clear of it", () => {
    expect(nextGuideSpot("bottom", { x: 0, y: 0, width: 200, height: 760 }, room)).toBe("bottom");
    expect(nextGuideSpot("top", { x: 300, y: 300, width: 400, height: 200 }, room)).toBe("top");
  });

  it("moves to a spot that leaves the area, its handles and its size clear", () => {
    expect(nextGuideSpot("bottom", { x: 300, y: 500, width: 400, height: 200 }, room)).toBe("top");
    expect(nextGuideSpot("bottom", { x: 300, y: 300, width: 400, height: 340 }, room)).toBe("top");
    expect(nextGuideSpot("top", { x: 300, y: 100, width: 400, height: 200 }, room)).toBe("bottom");
    expect(nextGuideSpot("bottom", { x: 430, y: 60, width: 560, height: 700 }, room)).toBe("left");
    expect(nextGuideSpot("bottom", { x: 10, y: 60, width: 560, height: 700 }, room)).toBe("right");
  });

  it("goes inside an area that leaves no room, clear of its bottom edge", () => {
    const area = { x: 40, y: 60, width: 920, height: 680 };
    expect(nextGuideSpot("bottom", area, room)).toBe("inside");
    expect(nextGuideSpot("inside", area, room)).toBe("inside");
    const box = guideBox("inside", area, room);
    expect(box.y + box.height).toBeLessThanOrEqual(area.y + area.height - 28);
    expect(box.x).toBe(300);
    expect(nextGuideSpot("inside", { x: 300, y: 100, width: 400, height: 200 }, room)).toBe("bottom");
  });
});

describe("guideBox", () => {
  it("sits at the edges of the view", () => {
    expect(guideBox("bottom", null, room)).toEqual({ x: 300, y: 666, width: 400, height: 110 });
    expect(guideBox("top", null, room)).toEqual({ x: 300, y: 80, width: 400, height: 110 });
    expect(guideBox("left", null, room).x).toBe(16);
    expect(guideBox("right", null, room).x).toBe(584);
    expect(guideBox("inside", null, room)).toEqual(guideBox("bottom", null, room));
  });
});

describe("showsGuide", () => {
  it("shows on the display holding the area held last, else where the pointer is", () => {
    expect(showsGuide(true, false, false)).toBe(true);
    expect(showsGuide(false, false, true)).toBe(true);
    expect(showsGuide(false, false, false)).toBe(false);
    expect(showsGuide(true, true, true)).toBe(false);
    expect(showsGuide(false, true, true)).toBe(false);
  });
});
