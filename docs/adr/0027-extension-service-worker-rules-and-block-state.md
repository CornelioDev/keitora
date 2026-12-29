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

## Addendum (T-4.3): paths, exceptions and a navigation listener

T-4.3 kept DNR for requests and added the listener this ADR planned, because DNR alone can't see every way a page opens. Three things were measured or found on the way: Chrome caps each regex at 2 KB of compiled RE2 memory, about 120 characters in practice (Edge 159, 2026-12-21), so one regex per path was refused every time; the browser hands DNR the URL with its fragment, after resolving dot segments (`%2e` included) but without decoding encoded letters or `%2F`; and a page served by a site's own service worker, `history.pushState` and fragment changes reach no DNR rule at all.

- **Request rules.** The core's path comparison is split into short rules, each checked with `isRegexSupported` before use; a browser that can't check regexes counts every one as refused. Per path, with its hosts in `requestDomains`: the path with the core's lenient joins; the path before an encoded separator, unless a `..` climbs out; and a leftover `..` that climbs into its last segment. Per set of hosts with path targets: every path with a percent-encoded unreserved character, and every path with an empty or `.` segment left in place. `#` ends a path, like `?`. Fallbacks always block more, never less: the plain path plus every ambiguous path on those hosts, then a shorter path, then the whole host; past 1,000 regex rules, one looser rule per path, then whole hosts. `main_frame`, `sub_frame` and `object` requests are redirected.
- **Exceptions** are `allow` rules at priority 2 that match only what the core exempts (the literal path with nothing ambiguous or encoded after it; a host-only exception through `requestDomains`), so they win over every target without ever exempting more than the core. An exception with an ambiguous path is skipped.
- **Normalization.** At priority 3, a host with trailing dots, on any site, is redirected to the same address without them, and the IPv4-mapped form of a listed IPv4 address to its dotted form, so that targets and exceptions judge the usual form.
- **Navigation listener.** One more permission, `webNavigation` (no `tabs`, no `storage`). The worker judges every top-frame http(s) navigation (`onBeforeNavigate`, `onCommitted`, `onHistoryStateUpdated`, `onReferenceFragmentUpdated`) with a TypeScript port of `keitora-core`'s `SiteMatcher`, and sends a blocked tab to the block page with `tabs.update`, naming only scheme and host. It acts exactly while the worker enforces a list, and keeps the last list while the state or the list is unknown. Frames stay with the rules.
- **Updates.** A rule update the browser refuses is retried after 1 s, doubling to 30 s, and a newer rule set replaces a pending retry, so an older set never comes back. The wait between blocklist reads goes back to 1 s when the state names a new list.

The shared T-1.4 fixture checks the rules (through a DNR fake whose regex cap and URL handling follow the measurements above) and the listener alike. Consequences: `webNavigation` adds the install warning "Read your browsing history", which force-installing by policy (T-5.1) avoids; the rules over-block odd URLs (encoded letters, empty segments) on hosts that have a path target; right after a browser restart the listener has no list until the service answers, while the persistent rules still apply (#246, T-4.5); blocked sites inside frames and navigations without a tab are left to the rules (#247, #248).

## Addendum (T-6.13): the block page goes back to the site

The block page used to stay, with no countdown, after the session ended or a break that doesn't block began. It now opens the site again by itself.

- **When.** The block-state contract gains the reason `break` (a session is running, but its break doesn't block) next to `idle`. The page leaves only on one of those two with `state: null`, in the worker's answer or in a push. A countdown at 00:00, `unreachable`, an unknown reason or no answer never makes it leave: none of them says that the site is open.
- **Only after the rules are gone.** The worker says `idle` or `break` once Chrome has removed the last dynamic rule, or had none, including after a refused update is retried. Said earlier, the leftover rule would send the tab straight back to the block page, again and again. Until then the worker repeats the last message, and a state that may block again silences the removal's end.
- **Where.** The exact address the tab was blocked on (the maintainer's decision, 2026-12-29). The worker remembers, by tab, the last one the navigation listener or its sweep judged blocked in the top frame, without user info, and forgets it when that tab visits an address that isn't blocked or a sweep finds it closed. The answer to the page's own read carries it as `returnTo`, only for a tab's top frame and only if its host and port are those of the page's `url` parameter, which the page checks again. A push reaches every page, so it never carries one; a page pushed `idle` or `break` before its answer waits for it up to 1 s after opening. Without `returnTo` (the worker or the browser restarted, or a link from another site redirected to the blocked one, which only the rules see), the page opens the home page of the site in `url`.
- **Why in memory, not in the block page's address.** The block page is web accessible, so any site can open it with a `url` of its choice, and would choose the exact address the extension opens. That address therefore still carries only the scheme and host. Nor is it saved: that would need the `storage` permission, for no more than a better landing after a restart.
- **How.** `location.replace`, once per page load, so that the back button doesn't land on the block page. Only in a tab's top frame: a page inside another site's frame just says that nothing blocks. So does one that names no valid site.
