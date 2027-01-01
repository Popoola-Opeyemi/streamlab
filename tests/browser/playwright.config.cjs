const path = require('node:path');
const { defineConfig } = require('@playwright/test');

const port = Number(process.env.STREAMLAB_BROWSER_PORT || 18080);
const baseURL = `http://127.0.0.1:${port}`;
const reports = path.resolve(__dirname, '../../test-results');

module.exports = defineConfig({
  testDir: __dirname,
  testMatch: '**/*.spec.cjs',
  outputDir: path.join(reports, 'browser-artifacts'),
  reporter: [['list'], ['html', { outputFolder: path.join(reports, 'playwright-report'), open: 'never' }]],
  workers: 1,
  timeout: 90000,
  expect: { timeout: 15000 },
  use: {
    baseURL,
    channel: 'chrome',
    permissions: ['clipboard-read', 'clipboard-write'],
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
  webServer: {
    command: `python3 ../../scripts/browser-server.py --port ${port}`,
    cwd: __dirname,
    url: `${baseURL}/api/health`,
    reuseExistingServer: false,
    timeout: 60000,
    gracefulShutdown: { signal: 'SIGTERM', timeout: 25000 },
    stdout: 'pipe',
    stderr: 'pipe',
  },
});
