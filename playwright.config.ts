import { defineConfig, devices } from "@playwright/test";

// The Code mode surfaces in a real browser (the P2 gate of the Code plan):
// `code-lab.html` mounts each one with a fake Tauri bridge, served by Vite's
// dev server on a port of its own. `pnpm test:e2e` runs the journeys.
const PORT = 1499;

export default defineConfig({
  testDir: "e2e",
  // Outside e2e/, which Biome checks: a run's records are not source.
  outputDir: ".playwright-results",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 30_000,
  reporter: [["list"]],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    viewport: { width: 1180, height: 820 },
    trace: "retain-on-failure",
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: `pnpm exec vite --port ${PORT} --strictPort --host 127.0.0.1`,
    url: `http://127.0.0.1:${PORT}/code-lab.html`,
    reuseExistingServer: false,
    timeout: 120_000,
  },
});
