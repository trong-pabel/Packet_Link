import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  outputDir: '../test-results',
  timeout: 60_000,
  workers: 3,
  reporter: 'list',
  projects: [
    { name: 'webkit', use: { ...devices['iPhone 13'], viewport: { width: 390, height: 844 } } },
    { name: 'edge', use: { channel: 'msedge', viewport: { width: 390, height: 844 }, hasTouch: true } },
  ],
});
