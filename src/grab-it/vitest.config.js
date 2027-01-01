import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
export default defineConfig({
    plugins: [react()],
    test: {
        restoreMocks: true,
        projects: [
            {
                extends: true,
                test: {
                    name: "logic",
                    environment: "node",
                    isolate: false,
                    include: ["src/**/*.test.ts"],
                    exclude: ["src/**/*.dom.test.ts"],
                    benchmark: { include: [] },
                },
            },
            {
                extends: true,
                test: {
                    name: "dom",
                    environment: "jsdom",
                    setupFiles: ["./src/test/setup.ts"],
                    include: ["src/**/*.test.tsx", "src/**/*.dom.test.ts"],
                    css: { include: [/\/overlay\/overlay\.css\?inline$/] },
                },
            },
        ],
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
            thresholds: { lines: 95, branches: 88 },
        },
        benchmark: {
            suppressExportGetterWarnings: true,
        },
    },
});
