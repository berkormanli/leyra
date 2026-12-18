import { defineConfig, devices } from "@playwright/test";

/**
 * End-to-end tests against a running stack (API on :3000, sync on :3001, frontend on :5173).
 * `bun run test:e2e` from the repo root; set PLAYWRIGHT_BASE_URL to target another deployment.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  testMatch: "**/*.e2e.ts",
  timeout: 30_000,
  fullyParallel: false,
  use: {
    baseURL: process.env.PLAYWRIGHT_BASE_URL || "http://localhost:5173",
    trace: "retain-on-failure"
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }]
});
