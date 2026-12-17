// SPDX-License-Identifier: MIT OR Apache-2.0

// The capability tauri-driver reads (wdio.conf.ts), which WebdriverIO's
// types don't know about.

declare global {
  namespace WebdriverIO {
    interface Capabilities {
      /**
       * The app tauri-driver starts, and the arguments msedgedriver passes
       * to its WebView2 browser.
       */
      "tauri:options"?: { application: string; args?: string[] };
    }
  }
}

export {};
