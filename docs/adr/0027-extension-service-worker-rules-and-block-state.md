# 0027 — Enforce sites in the extension with one persistent redirect rule, failing closed

- **Status:** Accepted
- **Date:** 2026-12-18

## Context

T-4.2 gives the Manifest V3 extension its service worker: it reads the session and the active blocklist from the service, through the native messaging host of T-4.1, and redirects blocked sites to the block page of T-4.4 with `declarativeNetRequest` (DNR). The worker is an untrusted client like the desktop app, so it only reads; the service decides what a session blocks.

Five constraints shaped it:

- **The main adversary is the user escaping their own session.** Anything that goes wrong between the browser and the service must leave sites blocked, not open them.
- **An MV3 service worker sleeps and restarts**, the host can be missing or restart, and the browser restarts. The rules must hold through all of that.
- **The host passes at most 1 MiB to the browser** and drops larger service frames without an answer (T-4.1), so a blocklist read can fail or never be answered.
- **DNR's own limits**: 5,000 dynamic rules and 1,000 regex rules, and one invalid rule rejects a whole update. A blocklist holds up to 500 site targets.
- **The block page needs the session state** (`keitora:block-state`, defined by T-4.4's tests), and must accept it only from its own extension.

## Decision

- **Permissions.** `declarativeNetRequestWithHostAccess` and `nativeMessaging`, with host access to `http://*/*` and `https://*/*` only, which DNR redirects need. No `externally_connectable`, `onMessageExternal`, `tabs`, `storage` or `key`: the development id stays derived from the extension's path.
- **Connection.** One native port to `io.github.corneliodev.keitora`. On every connection the worker sends `subscribe` and `get_state`; on disconnect it reconnects after 0.5 s, doubling to 5 s. Every request times out after 20 s; late, duplicate and unknown answers are dropped. Every frame, state and blocklist from the host is validated before use; a blocklist over 500 targets is refused whole, an invalid or over-long pattern is skipped.
- **What blocks.** Focus blocks, paused or not; a break blocks only when the blocklist has `block_during_breaks`; idle blocks nothing. The blocklist is `state.blocklist_id`, read with `get_blocklist` when the id changes, on `blocklist_changed` for it, and after every reconnection. A failed read is retried after 1 s, doubling to 60 s, while the state still names that list.
- **Fail closed.** The worker's decision is *unknown*, *nothing* or *block this list*. Rules change only on a valid state and, when it blocks, a valid read of its list. An error answer (including `frame_too_large`), an invalid answer, the host leaving or a timeout keeps the rules in place. Dynamic rules persist across browser restarts, so rules left by a previous run stay until a valid state says nothing blocks.
- **Rule shape.** Every domain and IPv4 address of the list goes into one rule: `requestDomains` (lowercase punycode, which covers subdomains by whole labels) plus the regex `^(https?://)(?:[^/?#]*@)?([^/?#]*).*$`, redirected with `regexSubstitution` to `chrome-extension://<id>/block-page/index.html?url=\1\2`, for `main_frame` and `sub_frame`. The block page so gets the request's scheme and host, never its path or user info. Each IPv6 address, and the IPv4-mapped form of each IPv4 address, gets an exact regex rule of its own, at most about 501 regex rules in all. Domain labels are limited to `[a-z0-9_-]` so that one odd host can't make Chrome reject the whole update. Each change is one atomic `updateDynamicRules` call that removes every old id and adds the new set, so no moment is unblocked.
- **Paths and exceptions wait for T-4.3.** DNR can't express the core's lenient path readings or its ambiguous-path rule (`keitora-core`'s `site.rs`), so T-4.3 adds a navigation listener with the same logic, checked against the shared fixture. Until then a path-only target blocks nothing, and an exception doesn't unblock a host target.
- **Block-state contract.** The worker answers only the read `{ type: "keitora:block-state" }` from a sender whose `id` is its own and whose `url` is in its own origin, synchronously, with `{ type, state }`. It pushes `{ type, state }` with `runtime.sendMessage` after every valid change, ignoring the rejection when no page is open. `state` is always present: `null` when nothing blocks or the state is unknown, otherwise what the page's own `parseState` accepts, with `strict` for lock kind `until_timer_ends` and `strictEndsAt` the read time plus `session_remaining_ms`. Those checks are built once into `shared/block-state.js`, which the worker and the page both import.
- **No `use_dynamic_url`.** The redirect target is baked into rules that outlive the browser session, and a dynamic URL changes every session. Web pages can therefore detect the extension by probing `block-page/index.html`; that is accepted.

## Alternatives considered

- **One redirect rule per target with `extensionPath`**: simpler, but `extensionPath` is static, so the block page couldn't name the host the user actually opened (a subdomain, or a Unicode name in punycode).
- **One regex rule per domain**: 500 targets would use half of Chrome's regex budget, and a list with IPv6 addresses could exceed it.
- **`declarativeNetRequest` with a fallback `block` rule**: a `block` rule needs no host access, so it would keep a site blocked if the user withholds the extension's site access, but with the browser's error page instead of the block page, and with a broader install warning. Withheld access is instead reported by T-4.6's heartbeat (#241).
- **Clearing the rules when the service is unreachable**: avoids blocking after a session ended while the service was down, but any way of cutting the connection would end blocking.
- **Session rules instead of dynamic rules**: they vanish when the browser restarts, which would leave sites open until the worker reconnects.

## Consequences

- Sites stay blocked through a sleeping worker, a missing or restarting host, and browser restarts. If the service is removed while the extension stays installed, the last list stays blocked until the extension is removed or a service says otherwise.
- A blocklist whose JSON exceeds 1 MiB is never applied in the browser (#242), and a failed `get_state` isn't retried until the next event or reconnection (#243).
- The extension enforces only while it is enabled and has site access; T-4.6 makes the service treat a missing extension, or withheld access, as a blocked browser (#241).
- Patterns that the browser's DNR can't take in one rule, such as paths, add a listener in T-4.3 rather than more rules.
