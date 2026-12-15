import { defineConfig } from "@playwright/test"

export default defineConfig({
  testDir: "./tests",
  testMatch: "**/*.spec.ts",
  timeout: 25000,
  workers: 2,
  retries: 0,
  use: { viewport: { width: 1210, height: 750 }, headless: true, screenshot: "only-on-failure" },
  reporter: "list",
})
