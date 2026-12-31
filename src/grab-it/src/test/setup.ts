import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import * as React from "react";
import { afterEach } from "vitest";

const internals = (React as unknown as Record<string, object | undefined>)
  .__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE;
if (internals) {
  Object.defineProperty(internals, "recentlyCreatedOwnerStacks", { get: () => Infinity, set: () => undefined });
}

HTMLCanvasElement.prototype.getContext = () => null;

configure({ asyncUtilTimeout: 5000 });

const LISTENER_TURNS = 20;

afterEach(async () => {
  cleanup();
  for (let turn = 0; turn < LISTENER_TURNS; turn++) await Promise.resolve();
  clearMocks();
});
