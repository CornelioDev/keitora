# 0026 — Run the desktop end-to-end tests against a debug build and a console service, with Microsoft's driver

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

T-3.15 adds end-to-end tests of the desktop app with WebdriverIO and `tauri-driver`, on the Windows runner: start a session from the interface, see the active-session screen, and confirm that Stop is disabled in strict mode. On Windows, `tauri-driver` drives the app's WebView2 through Microsoft's `msedgedriver`, whose version must match the installed WebView2 runtime.

Four constraints shaped it:

- **The app only talks to a trusted service.** A release build accepts only a pipe owned by SYSTEM or Administrators; a debug build trusts one served by the current user (ADR-0021). The tests can't install the service.
- **A strict session can't be stopped.** A test that starts one against the developer's own data would lock it for the whole session, and a blocklist with applications would end real programs.
- **`msedgedriver` has no published checksum**, and its version follows whatever WebView2 the machine has, so it can't be pinned in the repository.
- **On the GitHub runner, jobs run elevated**, and there WebView2 ignored the `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` variable through which `msedgedriver` asks it for a DevTools port, so no session could start.

## Decision

- **A debug build with the frontend embedded** (`tauri build --debug --no-bundle`), so the app trusts the console service without any change to the product.
- **A console service per run**: `keitora-service --console --data-dir <new temporary folder>`, started before the specs and stopped after them, with the folder deleted. The harness (`apps/desktop/e2e/harness.ts`) refuses to start if `\\.\pipe\keitora` is already served, a Keitora app is running or its ports are taken, stops only the processes it started, and never touches `%LOCALAPPDATA%\Keitora-dev` or an installed service. The specs use a blocklist with sites only.
- **`msedgedriver` from Microsoft, checked before every run**: downloaded over HTTPS from `msedgedriver.microsoft.com` for the WebView2 version in the registry (which must look like `a.b.c.d`), extracted into a temporary folder, and used only while its Authenticode signature is valid and from Microsoft Corporation, on every run, cached copy included. `tauri-driver` is pinned by version and installed with `--locked`.
- **Browser arguments go to WebView2, not to the app**: `webviewOptions.additionalBrowserArguments` carries `--accept-lang=en-US`, so the specs read English on any machine; `tauri:options.args` would only reach the app's command line.
- **On CI, a WebView2 policy instead of the variable**: a step of the job sets `HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments` for `keitora-desktop.exe` only, to `--remote-debugging-port=0 --accept-lang=en-US`. The runner is thrown away after the job. Developers run `just e2e` from a terminal that isn't elevated and don't set that policy on their own machines (CONTRIBUTING.md).
- **A separate command and CI job**: `just e2e` and the "Desktop end-to-end" job, outside `just check`, because the run builds the app and downloads a driver. A failed run prints a diagnosis of the app's start.

## Alternatives considered

- **A release build**: what users run, but it would need the service installed and running as SYSTEM, or a product change to trust the current user, which ADR-0021 rules out.
- **The developer's own service and data**: no setup, but a strict session would lock the developer's data, and results would depend on whatever lists exist.
- **`msedgedriver` from npm (`edgedriver`) or a third-party action**: these download the driver in an install script or need a new action allowed in the repository; pnpm's policy runs no install scripts, and the signature check does the same job.
- **Running the job without elevation**: not available on GitHub's Windows runners.

## Consequences

- The tests prove the interface, the IPC client and the service together, in the real WebView2, including real pointer clicks on overlays, which jsdom can't.
- A run replaces `target/debug/keitora-desktop.exe` with the build that embeds the frontend; the next `pnpm tauri dev` rebuilds it.
- If GitHub's runner updates WebView2 before Microsoft publishes the matching driver, the job fails with the download's status until it is published.
- The job isn't a required check of `main`'s ruleset yet; the maintainer decides once it has been green in more pull requests.
- Hardening of the harness is tracked in #230.
