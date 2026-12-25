import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  test: {
    css: { include: [/\/overlay\/overlay\.css\?inline$/] },
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    restoreMocks: true,
    coverage: {
      provider: "v8",
      include: ["src/**/*.{ts,tsx}"],
      exclude: [
        "src/**/*.test.{ts,tsx}",
        "src/**/*.bench.ts",
        "src/test/**",
        "src/app/bindings.ts",
      ],
      reporter: ["text-summary", "html", "lcov"],
      thresholds: { lines: 90, branches: 83 },
    },
    benchmark: {
      suppressExportGetterWarnings: true,
    },
  },
});
