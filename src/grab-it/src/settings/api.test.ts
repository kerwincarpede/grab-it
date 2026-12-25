import { describe, expect, it } from "vitest";
import {
  DEFAULT_AI_PREFERENCES,
  aiDescribes,
  aiProvider,
  destination,
  isLocalEndpoint,
  keepsLess,
  keystrokesHint,
  matchingPreset,
} from "./api";

describe("AI preferences", () => {
  it.each([
    ["http://localhost:11434/v1", true],
    ["http://127.0.0.1:1234/v1", true],
    ["http://[::1]:8080", true],
    ["https://api.openai.com/v1", false],
    ["https://localhost.example.com/v1", false],
    ["not a url", false],
  ])("tells whether %s stays on this computer: %s", (endpoint, local) => {
    expect(isLocalEndpoint(endpoint)).toBe(local);
  });

  it("describes only while the provider and automatic descriptions are on, as they are without the switch saved", () => {
    expect(aiDescribes({ enabled: true })).toBe(true);
    expect(aiDescribes({ enabled: true, automaticDescriptions: true })).toBe(true);
    expect(aiDescribes({ enabled: true, automaticDescriptions: false })).toBe(false);
    expect(aiDescribes({ enabled: false, automaticDescriptions: true })).toBe(false);
    expect(aiDescribes(null)).toBe(false);
  });

  it("takes an unset provider as the endpoint, naming where screenshots go", () => {
    expect(aiProvider({ provider: null })).toBe("endpoint");
    expect(destination({ provider: null, endpoint: " https://openrouter.ai/api/v1 " })).toBe("openrouter.ai");
    expect(destination({ provider: "endpoint", endpoint: "gpu-box" })).toBe("gpu-box");
    expect(destination({ provider: "claudeCode", endpoint: DEFAULT_AI_PREFERENCES.endpoint })).toBe("Anthropic, through Claude Code");
  });

  it("finds an endpoint's preset whatever its spacing and trailing slash", () => {
    expect(matchingPreset(" http://localhost:11434/v1/ ")?.id).toBe("ollama");
    expect(matchingPreset("http://localhost:11434/v2")).toBeNull();
  });
});

describe("Keep settings", () => {
  it.each([
    ["forever to 1 year", null, 365, true],
    ["30 days to 1 week", 30, 7, true],
    ["1 week to 30 days", 7, 30, false],
    ["no change", 30, 30, false],
    ["30 days to forever", 30, null, false],
  ])("may remove items only when shorter: %s", (_, previous, next, less) => {
    expect(keepsLess(previous, next)).toBe(less);
  });
});

it("says which platforms can leave out passwords from keystrokes", () => {
  expect(keystrokesHint(true)).toMatch(/except while you type a password/);
  expect(keystrokesHint(true)).toMatch(/Input Monitoring/);
  expect(keystrokesHint(false)).toMatch(/cannot tell when you type a password/);
});
