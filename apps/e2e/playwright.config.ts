import { defineConfig, devices } from "@playwright/test";

/**
 * End-to-end tests against a running stack: the API on :3000 serves the web app (the static SPA
 * built from pulsar-hub `products/leyra`, `bun run build-web-hub`, via LEYRA_WEB_DIR) and the sync
 * socket at /sync. `bun run test:e2e` from the repo root; set PLAYWRIGHT_BASE_URL to target
 * another deployment.
 */
export default defineConfig({
  testDir: "./tests",
  testMatch: "**/*.e2e.ts",
  timeout: 30_000,
  fullyParallel: false,
  use: {
    baseURL: process.env.PLAYWRIGHT_BASE_URL || "http://localhost:3000",
    trace: "retain-on-failure"
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }]
});
