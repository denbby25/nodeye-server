import { defineConfig } from '@playwright/test'

export default defineConfig({
  testDir: './tests',
  workers: 1,
  timeout: 40_000,
  use: {
    baseURL: process.env.NODEYE_LAYOUT_URL || 'http://127.0.0.1:4100',
    headless: true,
    launchOptions: process.env.NODEYE_LAYOUT_CHROME_PATH
      ? { executablePath: process.env.NODEYE_LAYOUT_CHROME_PATH }
      : undefined,
    colorScheme: 'light',
    reducedMotion: 'reduce',
    screenshot: 'only-on-failure',
  },
})
