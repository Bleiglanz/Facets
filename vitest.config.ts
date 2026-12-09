// Unit tests of the browser code (implementation3.md section 6): pure logic in web/logic/,
// without a browser. A test that needs the DOM asks for jsdom in its first line.
import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["web/**/*.test.ts"],
    environment: "node",
    coverage: {
      provider: "v8",
      include: ["web/logic/**/*.ts"],
      exclude: ["web/**/*.test.ts"],
      reporter: ["text"],
    },
  },
});
