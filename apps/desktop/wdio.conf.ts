// SPDX-License-Identifier: MIT OR Apache-2.0

// WebdriverIO's configuration for the end-to-end tests (`pnpm test:e2e`, or
// `just e2e` from the repository root). They drive the real app through
// tauri-driver and msedgedriver, against a real `keitora-service --console`;
// e2e/harness.ts says how it all starts and stops, and CONTRIBUTING.md
// ("End-to-end tests of the desktop app") what a run needs.

import { SevereServiceError } from "webdriverio";

import { DESKTOP_EXE, DRIVER_PORT, E2eEnvironment } from "./e2e/harness.ts";

const environment = new E2eEnvironment();

/**
 * Sets everything up before the specs. WebdriverIO only logs an error thrown
 * by `onPrepare` and runs the specs anyway, unless it is a
 * `SevereServiceError`, which ends the run.
 */
async function prepare(): Promise<void> {
  try {
    await environment.start();
  } catch (error) {
    throw new SevereServiceError(
      error instanceof Error ? error.message : String(error),
    );
  }
}

export const config: WebdriverIO.Config = {
  runner: "local",
  specs: ["./tests/acceptance-e2e/**/*.e2e.ts"],
  // One app at a time: it is single-instance, and there is one service.
  maxInstances: 1,

  // tauri-driver, started by the harness, turns `tauri:options` into the
  // msedgedriver capability that starts the app in WebView2.
  hostname: "127.0.0.1",
  port: DRIVER_PORT,
  capabilities: [
    {
      // Classic WebDriver: msedgedriver doesn't offer WebDriver BiDi for
      // WebView2 apps.
      "wdio:enforceWebDriverClassic": true,
      "tauri:options": {
        application: DESKTOP_EXE,
        // Arguments of the WebView2 browser, so the specs read the English
        // UI whatever the language of Windows. msedgedriver passes them in
        // `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`; `args` would go to the
        // app's own command line instead.
        webviewOptions: { additionalBrowserArguments: ["--accept-lang=en-US"] },
      },
    },
  ],

  framework: "mocha",
  mochaOpts: {
    ui: "bdd",
    // A test drives a whole flow, in a real app, on a possibly busy runner.
    timeout: 120_000,
  },
  reporters: ["spec"],
  logLevel: "warn",
  // How long `waitFor*` and `waitUntil` wait unless a spec says otherwise.
  waitforTimeout: 10_000,

  onPrepare: prepare,
  onComplete: (exitCode) => environment.stop(exitCode !== 0),
};
