import { defineConfig, devices } from "@playwright/test";

const PORT = Number(process.env.E2E_PORT ?? 8091);
export const BASE = `http://127.0.0.1:${PORT}`;

// One server with a fresh database (e2e/server.sh); the specs run in order and share it.
export default defineConfig({
  testDir: "e2e",
  outputDir: "e2e/test-results",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 90_000,
  expect: { timeout: 10_000 },
  reporter: [["list"]],
  use: {
    ...devices["Desktop Chrome"],
    baseURL: BASE,
    viewport: { width: 1440, height: 900 },
    locale: "en-US",
    timezoneId: "Europe/Berlin",
    trace: "retain-on-failure",
    // Native date inputs follow the process locale on Linux; the UI is English.
    launchOptions: { args: ["--lang=en-US"], env: { ...process.env, LANG: "en_US.UTF-8", LANGUAGE: "en_US", LC_ALL: "en_US.UTF-8" } },
  },
  webServer: {
    command: "bash e2e/server.sh",
    url: `${BASE}/healthz`,
    timeout: 600_000,
    reuseExistingServer: false,
    stdout: "ignore",
    stderr: "pipe",
    env: { E2E_PORT: String(PORT) },
  },
});
