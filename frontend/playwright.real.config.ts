import { defineConfig } from "@playwright/test";

// Phase 3 real-serve project: the card flow against a REAL mm-serve, not
// the mock. Run with `npm run test:e2e:real` (or
// `npx playwright test -c playwright.real.config.ts`). The mock suite
// (`playwright.config.ts`, `npm run test:e2e`) is untouched.
//
// - mm-serve: debug binary with `e2e/real-serve.toml` (`[primitive]`
//   enabled, dummy model), temp data dir under /tmp, port 8898. The
//   binary still requires `OPENAI_BASE_URL` + `OPENAI_API_KEY` at boot;
//   dummies suffice because primitive turns never call the model.
// - vite: proxies /api to the real serve via MM_UI_PORT, port 8903.

const servePort = 8898;

export default defineConfig({
  testDir: "./e2e",
  testMatch: /primitive-real\.spec\.ts/,
  timeout: 90_000,
  workers: 1,
  fullyParallel: false,
  use: {
    baseURL: "http://127.0.0.1:8903",
    viewport: { width: 1440, height: 900 },
  },
  webServer: [
    {
      command: `rm -rf /tmp/e2e-real-serve && OPENAI_BASE_URL=http://127.0.0.1:1 OPENAI_API_KEY=e2e-dummy ../target/debug/mm-serve --config e2e/real-serve.toml --data-dir /tmp/e2e-real-serve --port ${servePort}`,
      url: `http://127.0.0.1:${servePort}/api/health`,
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        OPENAI_BASE_URL: "http://127.0.0.1:1",
        OPENAI_API_KEY: "e2e-dummy",
      },
    },
    {
      command: `MM_UI_PORT=${servePort} npx vite --host 127.0.0.1 --port 8903 --strictPort`,
      url: "http://127.0.0.1:8903",
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        MM_UI_PORT: String(servePort),
      },
    },
  ],
});
