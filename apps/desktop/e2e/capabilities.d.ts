// SPDX-License-Identifier: MIT OR Apache-2.0

// The capability tauri-driver reads (wdio.conf.ts), which WebdriverIO's
// types don't know about.

declare global {
  namespace WebdriverIO {
    interface Capabilities {
      /**
       * The app tauri-driver starts, the arguments of its command line, and
       * the WebView2 options msedgedriver applies, such as the arguments it
       * passes to the WebView2 browser.
       */
      "tauri:options"?: {
        application: string;
        args?: string[];
        webviewOptions?: { additionalBrowserArguments?: string[] };
      };
    }
  }
}

export {};
