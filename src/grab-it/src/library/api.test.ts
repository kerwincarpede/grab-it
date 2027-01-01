import { describe, expect, it } from "vitest";
import {
  NO_FILTERS,
  baseName,
  buildQuery,
  categoryLabel,
  cleanedText,
  dateFilterLabel,
  dayLabel,
  dayStart,
  exportFilters,
  formatSize,
  groupByDay,
  isSearching,
  parseTags,
  splitFileName,
} from "./api";

describe("search queries", () => {
  it("turns typed words and filters into a query", () => {
    expect(buildQuery("  invoice ", NO_FILTERS)).toEqual({ text: "invoice", from: null, to: null, app: null, tag: null });
    expect(isSearching(buildQuery(" ", NO_FILTERS))).toBe(false);
    const query = buildQuery("", {
      app: "code",
      tag: "bug",
      category: "",
      fromDate: "2026-03-01",
      toDate: "2026-03-31",
    });
    expect(query).toEqual({
      text: "",
      app: "code",
      tag: "bug",
      from: new Date(2026, 2, 1).getTime(),
      to: new Date(2026, 3, 1).getTime(),
    });
    expect(isSearching(query)).toBe(true);
  });

  it("reads date inputs as local days", () => {
    expect(dayStart("")).toBeNull();
    expect(dayStart("March 1")).toBeNull();
    expect(dayStart("2026-12-31", 1)).toBe(new Date(2027, 0, 1).getTime());
  });
});

describe("dates", () => {
  const now = new Date(2026, 10, 14, 15).getTime();

  it("names recent days relatively and older ones by date", () => {
    expect(dayLabel(new Date(2026, 10, 14).getTime(), now).title).toBe("Today");
    expect(dayLabel(new Date(2026, 10, 13).getTime(), now).title).toBe("Yesterday");
    const tuesday = new Date(2026, 10, 10);
    expect(dayLabel(tuesday.getTime(), now)).toEqual({
      title: tuesday.toLocaleDateString(undefined, { weekday: "long" }),
      subtitle: tuesday.toLocaleDateString(undefined, { month: "long", day: "numeric" }),
    });
    const older = dayLabel(new Date(2026, 9, 1).getTime(), now);
    expect(older.subtitle).toBeNull();
    expect(older.title).toContain("1");
    expect(older.title).not.toContain("2026");
    expect(dayLabel(new Date(2025, 9, 1).getTime(), now).title).toContain("2025");
  });

  it("groups newest-first shots into local days", () => {
    const groups = groupByDay([
      { capturedAt: new Date(2026, 10, 14, 23).getTime() },
      { capturedAt: new Date(2026, 10, 14, 0, 5).getTime() },
      { capturedAt: new Date(2026, 10, 13, 23, 59).getTime() },
    ]);
    expect(groups.map((group) => group.items.length)).toEqual([2, 1]);
    expect(groups[0].day).toBe(new Date(2026, 10, 14).getTime());
  });

  const short = (month: number, day: number) =>
    new Date(2026, month - 1, day).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  const dated = (year: number, month: number, day: number) =>
    new Date(year, month - 1, day).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });

  it.each([
    ["", "", null],
    ["2026-11-14", "2026-11-14", "Today"],
    ["2026-11-08", "2026-11-14", "Past 7 days"],
    ["2026-10-16", "2026-11-14", "Past 30 days"],
    ["2026-01-01", "2026-11-14", "This year"],
    ["2026-03-01", "2026-03-05", `${short(3, 1)} – ${short(3, 5)}`],
    ["2026-03-01", "2026-03-01", short(3, 1)],
    ["2026-03-01", "", `Since ${short(3, 1)}`],
    ["", "2026-03-05", `Until ${short(3, 5)}`],
    ["2024-02-29", "2025-02-28", `${dated(2024, 2, 29)} – ${dated(2025, 2, 28)}`],
    ["2025-12-30", "2026-01-02", `${dated(2025, 12, 30)} – ${dated(2026, 1, 2)}`],
    ["2025-03-01", "", `Since ${dated(2025, 3, 1)}`],
  ])("labels the dates %j to %j as %j", (from, to, label) => {
    expect(dateFilterLabel(from, to, now)).toBe(label);
  });
});

describe("exports", () => {
  it.each([
    [{ kind: "image", fileName: "a.png" }, ["png", "jpg", "jpeg", "webp"]],
    [{ kind: "video", fileName: "a.mp4" }, ["mp4"]],
    [{ kind: "gif", fileName: "a" }, ["gif"]],
  ] as const)("offers the endings %j exports as", (shot, endings) => {
    expect(exportFilters(shot).flatMap(({ extensions }) => extensions)).toEqual(endings);
  });
});

describe("names", () => {
  it.each([
    ["Grab-it 1.png", "Grab-it 1", ".png"],
    ["v1.2 notes.mp4", "v1.2 notes", ".mp4"],
    ["no extension", "no extension", ""],
    [".hidden", ".hidden", ""],
  ])("splits %j so a rename keeps its extension", (fileName, stem, extension) => {
    expect(splitFileName(fileName)).toEqual({ stem, extension });
  });

  it("takes the last part of a path on any system", () => {
    expect(baseName("/home/me/Shots")).toBe("Shots");
    expect(baseName("C:\\Users\\me\\Shots")).toBe("Shots");
  });

  it("splits tags on commas and drops empty ones", () => {
    expect(parseTags(" bug, ,design ,")).toEqual(["bug", "design"]);
    expect(parseTags("")).toEqual([]);
  });

  it("names categories, capitalising one it does not know", () => {
    expect(categoryLabel("error")).toBe("Error / dialog");
    expect(categoryLabel("browser")).toBe("Browser / web page");
    expect(categoryLabel("spreadsheet")).toBe("Spreadsheet");
  });
});

describe("sizes", () => {
  const MB = 1024 ** 2;

  it.each([
    [0, "0 B"],
    [1023, "1023 B"],
    [412 * 1024, "412 KB"],
    [4.7 * MB, "4.7 MB"],
    [57.4 * MB, "57 MB"],
    [6.3 * 1024 * MB, "6.3 GB"],
    [2048 * MB * MB, "2048.0 TB"],
  ])("writes %d bytes as %s", (bytes, size) => {
    expect(formatSize(bytes)).toBe(size);
  });

  it("words the cleanup notice for one item and for many", () => {
    expect(cleanedText({ count: 1, bytes: 4_404_019, failed: 0 })).toBe("Cleanup removed 1 old item (4.2 MB)");
    expect(cleanedText({ count: 12, bytes: 340 * MB, failed: 0 })).toBe("Cleanup removed 12 old items (340 MB)");
  });
});
