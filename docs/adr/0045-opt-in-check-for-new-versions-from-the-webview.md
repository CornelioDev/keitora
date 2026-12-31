# 0045 — Check for new versions from the webview, only if the user says yes

- **Status:** Accepted
- **Date:** 2026-12-31

## Context

The first beta is installed by hand, from GitHub's releases. Without a notice, testers keep an old version after a fix is published. Keitora had no network access at all: the app said it never connects to the internet, and its Content Security Policy only allowed Tauri's IPC.

T-6.20 asks for a notice of new versions that the user has to accept, and that neither downloads nor installs anything.

## Decision

- **Opt-in.** The app asks once. Until the answer is yes, it makes no request. Settings changes the answer. It is kept with the app's other preferences ([ADR-0024](0024-desktop-preferences-in-local-storage.md)), under `keitora.updateCheck`.
- **From the webview, with `fetch`.** While the answer is yes, the interface asks `https://api.github.com/repos/CornelioDev/keitora/releases` when the app starts and every 24 hours. A failed check (no network, an error status or an unexpected answer) is tried again after 5 minutes, doubling up to 24 hours, as the app can start with Windows before the network is up; a success goes back to 24 hours. No Rust HTTP client or TLS stack is added, and the service, the protocol and the extension don't change. The Content Security Policy gains that address, path included, in `connect-src`, and nothing else; the only new permission is `core:app:allow-version`.
- **What GitHub sees:** the computer's IP address, details of the built-in browser (the WebView2 runtime's user agent, with its version, and the language), that the request comes from Keitora (its address and the app's origin, `http://tauri.localhost`) and the time. No identifier, cookie, referrer, version number of the app, blocklist, history or other usage data is sent.
- **The answer is untrusted.** At most 2 MiB of it is read. Only tags of the form `v<SemVer>`, of at most 64 characters, of releases that aren't drafts, are used, pre-releases included. Nothing else in it is kept or shown, and no address comes from it.
- **The releases page** is opened by a local command, `open_releases_page`, which takes no argument: the address is a constant in Rust. It is opened with `ShellExecuteExW`, wrapped by `keitora_sys::shell`, which takes only `https://` addresses, on a thread of its own.
- **A notice, not an updater.** The user downloads and installs as before. Automatic updates are T-6.4.

## Consequences

- The app is no longer free of network access for those who say yes, and the user guide says so.
- A compromised interface could now send data to GitHub in requests for the releases list, such as in its query. The Content Security Policy keeps every other destination and path closed.
- GitHub limits anonymous requests by IP address. A refused or failed check shows nothing and is tried again later, or at the next start.
- A request from Rust would have kept the CSP closed, at the cost of an HTTP and TLS dependency in the app.
