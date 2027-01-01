import { describe, expect, it } from "vitest";
import type { OcrLine } from "../library/api";
import { DEFAULT_STYLE } from "./model";
import { bareWord, blursFor, coverMargin, findDetails, findWord, luhn, padded, privateReport, wordAt } from "./redact";

const WORD_HEIGHT = 10;
const LINE_GAP = 20;

function lines(...texts: string[]): OcrLine[] {
  return texts.map((text, row) => {
    const y = row * LINE_GAP;
    let x = 0;
    const words = text.split(" ").map((word) => {
      const box = { text: word, x, y, width: word.length * 10, height: WORD_HEIGHT };
      x += box.width + 5;
      return box;
    });
    const last = words[words.length - 1];
    return { text, x: 0, y, width: last.x + last.width, height: WORD_HEIGHT, words };
  });
}

describe("luhn", () => {
  it("accepts valid card numbers and rejects others", () => {
    expect(luhn("4111 1111 1111 1111")).toBe(true);
    expect(luhn("5500-0000-0000-0004")).toBe(true);
    expect(luhn("4111 1111 1111 1112")).toBe(false);
    expect(luhn("")).toBe(false);
  });
});

describe("findDetails", () => {
  it("finds an email and covers just its word", () => {
    const found = findDetails(lines("Write to jane.doe@example.com today"));
    expect(found).toEqual([
      { kind: "email", text: "jane.doe@example.com", rects: [{ x: 80, y: 0, width: 200, height: WORD_HEIGHT }] },
    ]);
  });

  it("finds international and local phone numbers of at least 7 digits", () => {
    const found = findDetails(lines("Call +44 20 7946 0958 now", "or (555) 123-4567", "desk 555.0100", "room 42"));
    expect(found.map((detail) => [detail.kind, detail.text])).toEqual([
      ["phone", "+44 20 7946 0958"],
      ["phone", "(555) 123-4567"],
      ["phone", "555.0100"],
    ]);
    expect(found[0].rects).toEqual([{ x: 45, y: 0, width: 145, height: WORD_HEIGHT }]);
  });

  it("skips dates and short numbers", () => {
    expect(findDetails(lines("Saved 2026-11-17 at 09:00", "Order 12345"))).toEqual([]);
  });

  it("finds Luhn-checked card numbers with spaces or dashes as one match", () => {
    const found = findDetails(lines("Card 4111 1111 1111 1111", "Card 5500-0000-0000-0004", "Ref 4111 1111 1111 1112"));
    expect(found.map((detail) => [detail.kind, detail.text])).toEqual([
      ["card", "4111 1111 1111 1111"],
      ["card", "5500-0000-0000-0004"],
    ]);
    expect(found[0].rects).toEqual([{ x: 45, y: 0, width: 175, height: WORD_HEIGHT }]);
  });

  it.each([
    ["4111 1111 1111 1111 12/26", "4111 1111 1111 1111"],
    ["4111 1111 1111 1111 123", "4111 1111 1111 1111"],
    ["Qty 2 4111 1111 1111 1111", "4111 1111 1111 1111"],
    ["Qty 2 4111111111111111 x", "4111111111111111"],
    ["2 5500-0000-0000-0004 12-26 123", "5500-0000-0000-0004"],
    ["Amex 3782 822463 10005 1234", "3782 822463 10005"],
    ["4111 1111 1111 1111-", "4111 1111 1111 1111"],
    ["2026-12-26 14:05 4111 1111 1111 1111", "4111 1111 1111 1111"],
  ])("finds the card number in %s", (text, card) => {
    expect(findDetails(lines(text)).filter((detail) => detail.kind === "card").map((detail) => detail.text)).toEqual([card]);
  });

  it("finds two card numbers on one line, and a phone number after a card", () => {
    const found = findDetails(lines("4111 1111 1111 1111 5500 0000 0000 0004", "4111 1111 1111 1111 082 555 0100"));
    expect(found.map((detail) => detail.text).join(" ")).toBe("4111 1111 1111 1111 5500 0000 0000 0004 4111 1111 1111 1111 082 555 0100");
  });

  it("does not take a row of small numbers for a card", () => {
    expect(findDetails(lines("12 34 56 78 90 12 34 56 78 90 12 34 56")).filter((detail) => detail.kind === "card")).toEqual([]);
  });

  it.each([
    ["2026-12-26 14:05"],
    ["2026-12-26 14:05:33.120 INFO started"],
    ["26.12.2026 14:05 48213 report.txt"],
    ["2026-12-26 1024 notes.txt"],
    ["26-12-2026 09:15"],
  ])("leaves the date and time in %s alone", (text) => {
    expect(findDetails(lines(text))).toEqual([]);
  });

  it.each([
    ["2026-12-26 14:05 082 555 0100", "082 555 0100"],
    ["01.23.45.67.89", "01.23.45.67.89"],
    ["12-34-5678 90", "12-34-5678 90"],
    ["082-12-12345", "082-12-12345"],
  ])("still finds the phone number in %s", (text, phone) => {
    expect(findDetails(lines(text)).map((detail) => [detail.kind, detail.text])).toEqual([["phone", phone]]);
  });

  it("finds street addresses with a number, a name and a suffix", () => {
    const found = findDetails(lines("Ship to 221B Baker Street, London", "1600 Pennsylvania Ave NW", "the 3 little pigs"));
    expect(found.map((detail) => [detail.kind, detail.text])).toEqual([
      ["address", "221B Baker Street"],
      ["address", "1600 Pennsylvania Ave"],
    ]);
  });

  it("finds addresses with an ordinal or in capitals", () => {
    const found = findDetails(lines("Meet at 350 5th Avenue", "12 HIGH ST"));
    expect(found.map((detail) => detail.text)).toEqual(["350 5th Avenue", "12 HIGH ST"]);
  });

  it.each([
    "12-14 High Street",
    "12–14 High Street",
    "12A-14B High Street",
    "45 van Riebeeck Street",
    "8 van der Merwe Road",
    "10 Simon van der Stel Ave",
    "221, Baker Street",
    "12-14, de Waal Drive",
  ])("finds the whole of the address %s", (address) => {
    const found = findDetails(lines(`Ship to ${address}, please`));
    expect(found.map((detail) => [detail.kind, detail.text])).toEqual([["address", address]]);
  });

  it.each([
    ["Saved 2 files to Drive"],
    ["Copied 3, Google Drive is full"],
    ["Steps 1-2 Google Drive"],
    ["Copie 2 de Google Drive"],
    ["In 2024, Wall Street fell"],
    ["On May 5, Wall Street fell"],
    ["On 2024-05-12 Wall Street fell"],
    ["Choose 3, then open the Drive"],
    ["took 12 van loads down the Road"],
    ["Step 2 Click Close"],
    ["You have 3 new messages in your drive"],
    ["all 4 of them went that way"],
    ["Inbox 12", "Settings", "Close"],
    ["Inbox 12", "Archive", "Shared", "Drive"],
  ])("does not take ordinary text for an address: %s", (...texts: string[]) => {
    expect(findDetails(lines(...texts))).toEqual([]);
  });

  it("finds an address whose street seems to go on over more lines", () => {
    const found = findDetails(lines("3 High Street", "de Google", "My Street"));
    expect(found.map((detail) => detail.text)).toEqual(["3 High Street"]);
  });

  it("gives a match across two lines one rect per line", () => {
    const found = findDetails(lines("at 10 Downing", "Street please"));
    expect(found).toHaveLength(1);
    expect(found[0].kind).toBe("address");
    expect(found[0].rects).toEqual([
      { x: 25, y: 0, width: 95, height: WORD_HEIGHT },
      { x: 0, y: LINE_GAP, width: 60, height: WORD_HEIGHT },
    ]);
  });

  it.each([
    "Balance: R 12 450.00",
    "R 1 234 567.89 due",
    "Total 1 234 567,89 kr",
    "$ 1234567",
    "Paid 12 450 000 ZAR",
    "€1.234.567,00",
  ])("leaves the amount of money in %s alone", (text) => {
    expect(findDetails(lines(text))).toEqual([]);
  });

  it.each(["082 555 0199", "R 082 555 0199", "+27 82 555 0199", "Call 555 010 1234"])("still finds the phone number in %s", (text) => {
    expect(findDetails(lines(text)).map((detail) => detail.kind)).toEqual(["phone"]);
  });

  it("finds nothing in ordinary text", () => {
    expect(findDetails(lines("Order pineapple today"))).toEqual([]);
    expect(findDetails([])).toEqual([]);
  });
});

describe("phone numbers beside other numbers", () => {
  const phones = (...texts: string[]) => findDetails(lines(...texts)).map((detail) => [detail.kind, detail.text]);

  it.each([
    ["100234 082 123 4567 Paid", ["082 123 4567"]],
    ["Mia Lopez 5551234567 $45.00", ["5551234567"]],
    ["27821234567 R 120.00", ["27821234567"]],
    ["082 123 4567 083 765 4321", ["082 123 4567", "083 765 4321"]],
    ["555-123-4567 555-987-6543", ["555-123-4567", "555-987-6543"]],
    ["100234 +27 82 123 4567 Paid", ["+27 82 123 4567"]],
    ["555-123-4567x89", ["555-123-4567x89"]],
    ["(555) 987-6543 ext. 210", ["(555) 987-6543 ext. 210"]],
  ])("finds the numbers in %s", (text, numbers) => {
    expect(phones(text)).toEqual(numbers.map((number) => ["phone", number]));
  });

  it.each([
    ["100234 100235 100236 100237"],
    ["4500000 ZAR 3900000 ZAR"],
    ["12 450 000 ZAR"],
    ["1920 1080 3840 2160 5120 2880"],
    ["Order 100234 2026-11-17 R 1 200.00"],
    ["Order 100234 17/11/2026 $45.00 $120.00"],
  ])("leaves %s alone", (text) => {
    expect(phones(text)).toEqual([]);
  });
});

describe("text read in pieces", () => {
  function pieces(height: number, ...parts: [string, number][]): OcrLine[] {
    return parts.map(([text, x], i) => {
      const box = { x, y: i % 2, width: text.length * 10, height };
      return { text, ...box, words: [{ text, ...box }] };
    });
  }

  it("finds a card and a phone number whose groups came back as lines of their own", () => {
    const card = findDetails(pieces(20, ["4111", 0], ["1111", 50], ["1111", 100], ["1111", 150]));
    expect(card.map((detail) => [detail.kind, detail.text])).toEqual([["card", "4111 1111 1111 1111"]]);
    expect(card[0].rects).toEqual([{ x: 0, y: 0, width: 190, height: 21 }]);
    const phone = findDetails(pieces(20, ["082", 0], ["555", 40], ["0100", 80]));
    expect(phone.map((detail) => detail.text)).toEqual(["082 555 0100"]);
  });

  it("keeps table columns and separate rows apart", () => {
    expect(findDetails(pieces(20, ["4111", 0], ["1111", 150], ["1111", 300], ["1111", 450]))).toEqual([]);
    expect(findDetails(lines("082", "555", "0100"))).toEqual([]);
  });

  it("covers the first name when a space was read after its dot", () => {
    expect(findDetails(lines("Mail bill. lee@example.com now")).map((detail) => detail.text)).toEqual(["bill. lee@example.com"]);
  });
});

describe("emails whose text was misread", () => {
  const emails = (...texts: string[]) => findDetails(lines(...texts)).map((detail) => [detail.kind, detail.text]);

  it.each([
    "bill.lee?example.com",
    "bill.lee©example.com",
    "bill.leeGexample.com",
    "user1001Gexample.com",
    "bill.lee0example.com",
    "bill.lee@example. com",
    "bill.lee@ example.com",
    "bill.lee@example.c0m",
    "b\u0456ll.lee@example.com",
  ])("finds %s", (address) => {
    expect(emails(`Mail ${address} now`)).toHaveLength(1);
    expect(emails(`Mail ${address} now`)[0][0]).toBe("email");
  });

  it("finds an address that lost its @ when the page has others at that domain", () => {
    expect(emails("ann@example.com", "bill.leeexample.com")).toEqual([
      ["email", "ann@example.com"],
      ["email", "bill.leeexample.com"],
    ]);
    expect(emails("bill.leeexample.com")).toEqual([]);
  });

  it("covers the whole of an address that lost its @ when one domain begins another", () => {
    const found = emails("Sydney kim@acme.com.au", "Head office ann@acme.com", "salesacme.com.au", "bobacme.com\u0130").map(([, text]) => text);
    expect(found).toEqual(["kim@acme.com.au", "ann@acme.com", "salesacme.com.au", "bobacme.com"]);
  });

  it.each([
    "Read TheGuardian.com and www.example.com",
    "Open https://example.com/search?example.com now",
    "https://shop.example.co.uk/cart?id=12&ref=mail.com",
    "AT&T Inc. and R&D. Done",
    "api.example.com and docs.google.com",
    "BBCGoodFood.com recipes",
    "Is it ready? example.com is down",
    "Copyright © example.com 2026",
    "Costs €20 at example.com",
    "main.rs lib.rs index.html config.dev",
    "version2.0 node.io v10.15.io",
    "Hello. World",
    "ping 10.0.0.1 from web01.example.com",
    "office365.com photo500px.com",
  ])("takes no address from %s", (text) => {
    expect(emails(text)).toEqual([]);
  });

  it("leaves web addresses alone beside an email at the same domain", () => {
    expect(emails("ann@example.com", "www.example.com", "https://example.com/a", "shop.example.com").map(([, text]) => text)).toEqual(["ann@example.com"]);
  });

  function workGrowth(find: (length: number) => void, short: number, times: number): number {
    const least = [short, short * times].map(() => Infinity);
    for (let round = 0; round < 5; round += 1) {
      [short, short * times].forEach((length, i) => {
        const before = process.cpuUsage();
        find(length);
        const { user, system } = process.cpuUsage(before);
        least[i] = Math.min(least[i], user + system);
      });
    }
    return least[1] / least[0];
  }

  it("does work in step with the length of a page of addresses at many domains", () => {
    const rows = Array.from({ length: 4000 }, (_, i) => [`ann${i}@shop${i}.example.com`, `bill.leeshop${i}.example.com`]).flat();
    expect(emails(...rows)).toEqual(rows.map((text) => ["email", text]));
    const pages = new Map([500, 4000].map((length) => [length, lines(...rows.slice(0, length * 2))]));
    expect(workGrowth((length) => findDetails(pages.get(length) ?? []), 500, 8)).toBeLessThan(28);
  });

  it.each(["a.b-", "aaaa", "x0", "a1. ", "a%", "x@a.b-"])("does work in step with the length of text that repeats %s", (part) => {
    const find = (length: number) => findDetails(lines(part.repeat(length)));
    expect(workGrowth(find, 5000, 8)).toBeLessThan(28);
  });
});

describe("privateReport", () => {
  it("counts what was blurred", () => {
    expect(privateReport({ blurred: 1 })).toEqual({ text: "Blurred 1 private detail" });
    expect(privateReport({ blurred: 3 })).toEqual({ text: "Blurred 3 private details" });
    expect(privateReport({ blurred: 0 })).toEqual({ text: "No private details found" });
  });

  it("says what could not be checked, and why", () => {
    expect(privateReport({ blurred: 2, facesError: "no model" })).toEqual({ text: "Blurred 2 private details. Faces weren't checked.", detail: "no model" });
    expect(privateReport({ blurred: 0, facesError: "no model" })).toEqual({ text: "No private text found. Faces weren't checked.", detail: "no model" });
    expect(privateReport({ blurred: 1, textError: "no words" })).toEqual({ text: "Blurred 1 private detail. Text wasn't checked.", detail: "no words" });
    expect(privateReport({ blurred: 0, textError: "no words" })).toEqual({ text: "No faces found. Text wasn't checked.", detail: "no words" });
    expect(privateReport({ blurred: 0, textError: "no words", facesError: "no model" })).toEqual({ text: "Blur private details failed: no words" });
  });
});

describe("findWord", () => {
  const text = lines("Pineapple, pineapples and PINEAPPLE", "more pineapple");

  it("matches whole words, ignoring case and surrounding punctuation", () => {
    expect(findWord(text, "pineapple")).toEqual([
      { x: 0, y: 0, width: 100, height: WORD_HEIGHT },
      { x: 245, y: 0, width: 90, height: WORD_HEIGHT },
      { x: 45, y: LINE_GAP, width: 90, height: WORD_HEIGHT },
    ]);
    expect(findWord(text, "Pineapple,")).toHaveLength(3);
  });

  it("matches nothing for punctuation alone", () => {
    expect(findWord(text, "...")).toEqual([]);
    expect(bareWord("(hello!)")).toBe("hello");
  });

  it("finds the word under a point", () => {
    expect(wordAt(text, { x: 50, y: 5 })).toBe("Pineapple,");
    expect(wordAt(text, { x: 50, y: LINE_GAP + 5 })).toBe("pineapple");
    expect(wordAt(text, { x: 1000, y: 5 })).toBeNull();
  });
});

describe("blursFor", () => {
  it("makes padded Blur shapes, one per distinct rect, kept within the capture", () => {
    const rect = { x: 0, y: 10, width: 20, height: 10 };
    const shapes = blursFor([rect, rect], { ...DEFAULT_STYLE, blurMode: "blur" }, { width: 100, height: 100 });
    expect(shapes).toHaveLength(1);
    expect(shapes[0]).toMatchObject({
      type: "blur",
      mode: "blur",
      x: 0,
      y: 6,
      width: 24,
      height: 18,
    });
    expect(blursFor([rect], DEFAULT_STYLE)[0].mode).toBeUndefined();
  });

  it("hides text by its height, and a big face by its size", () => {
    const strength = (height: number, style = DEFAULT_STYLE as Parameters<typeof blursFor>[1]) =>
      blursFor([{ x: 0, y: 0, width: 900, height }], style)[0].pixelSize;
    expect(strength(14)).toBe(14);
    expect(strength(14, { blurStrength: 24 })).toBe(24);
    expect(strength(60)).toBe(57);
    expect(strength(900)).toBe(150);
    expect(strength(900, { blurMode: "blur" })).toBe(300);
    expect(blursFor([{ x: 0, y: 0, width: 9, height: 9 }], { blurMode: "solid" })[0]).toMatchObject({ solid: true });
  });

  it("pads without bounds on every side", () => {
    expect(padded({ x: 10, y: 10, width: 5, height: 5 })).toEqual({
      x: 8,
      y: 8,
      width: 9,
      height: 9,
    });
  });

  it("reaches further past the box as the text grows", () => {
    expect([1, 14, 40, 60, 400].map(coverMargin)).toEqual([2, 5, 14, 21, 32]);
  });
});
