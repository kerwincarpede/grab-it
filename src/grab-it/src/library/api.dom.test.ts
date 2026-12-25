import { describe, expect, it } from "vitest";
import { pendingAiNotice, shotWords, type AiNotice, type OcrLine } from "./api";
import { DEFAULT_AI_PREFERENCES, type AiPreferences } from "../settings/api";
import { mockCommands } from "../test/mockCommands";
import { testSettings } from "../test/settingsFixture";

const lines: OcrLine[] = [
  {
    text: "Order pineapple today",
    x: 120,
    y: 60,
    width: 400,
    height: 40,
    words: [
      { text: "Order", x: 120, y: 62, width: 110, height: 36 },
      { text: "pineapple", x: 245, y: 60, width: 170, height: 40 },
      { text: "today", x: 430, y: 62, width: 90, height: 36 },
    ],
  },
];

describe("shotWords", () => {
  it("asks for the shot's lines and resolves to them", async () => {
    const calls = mockCommands({ library_words: () => lines });

    await expect(shotWords(7)).resolves.toEqual(lines);
    expect(calls).toEqual([{ cmd: "library_words", payload: { id: 7 } }]);
  });

  it("resolves to null for a shot without word boxes", async () => {
    mockCommands({ library_words: () => null });

    await expect(shotWords(3)).resolves.toBeNull();
  });

  it("rejects with the backend's message", async () => {
    mockCommands({
      library_words: () => {
        throw "no shot 99";
      },
    });

    await expect(shotWords(99)).rejects.toBe("no shot 99");
  });
});

describe("pendingAiNotice", () => {
  const pending = { noticePending: true };
  const describing = { ...pending, enabled: true };

  it.each<[string, Partial<AiPreferences>, AiNotice | null]>([
    ["invites a user who never chose a provider", pending, { kind: "invite" }],
    ["names Claude Code while it describes", { ...describing, provider: "claudeCode" }, { kind: "enabled", provider: "claudeCode" }],
    ["names Codex while it describes", { ...describing, provider: "codex" }, { kind: "enabled", provider: "codex" }],
    ["is null once dismissed", { enabled: true, provider: "claudeCode" }, null],
    ["is null once the chosen provider was turned off", { ...pending, provider: "claudeCode" }, null],
    ["is null once descriptions were turned off", { ...describing, provider: "claudeCode", automaticDescriptions: false }, null],
    ["is null once switched to an endpoint", { ...describing, provider: "endpoint" }, null],
  ])("%s", async (_, ai, notice) => {
    mockCommands({ get_settings: () => testSettings({ ai: { ...DEFAULT_AI_PREFERENCES, ...ai } }) });
    await expect(pendingAiNotice()).resolves.toEqual(notice);
  });
});
