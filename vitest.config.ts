// Unit tests of the browser code (implementation3.md section 6): pure logic in web/logic/,
// without a browser. A test that needs the DOM asks for jsdom in its first line.
import { defineConfig } from "vitest/config";

// One time zone for every run: local-time rules are tested in a zone that is not UTC.
process.env.TZ = "Europe/Berlin";

export default defineConfig({
  test: {
    include: ["web/**/*.test.ts"],
    environment: "node",
    coverage: {
      provider: "v8",
      include: ["web/logic/**/*.ts"],
      exclude: ["web/**/*.test.ts"],
      reporter: ["text"],
      // implementation3.md section 7: the run fails below 85 % of the lines.
      thresholds: { lines: 85 },
    },
  },
});
