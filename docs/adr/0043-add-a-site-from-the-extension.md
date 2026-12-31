# 0043 — Add the current site from the extension, with a request that can only add

- **Status:** Accepted
- **Date:** 2026-12-30

## Context

A distracting site is noticed while browsing, and adding it to a blocklist meant leaving the browser for the desktop app. T-6.17 asks the extension's popup to add the site of the current tab to a blocklist the user chooses.

Until now the extension only read: the native messaging host forwarded `get_state`, `get_blocklist`, `subscribe` and the heartbeat ([ADR-0004](0004-native-messaging-bridge.md), [ADR-0028](0028-extension-heartbeat-and-browsers-without-it.md)). The extension is untrusted, and any site can frame its block page, so the way to change something has to stay as narrow as what the user asks for.

## Decision

- **A request that can only add one site.** `AddSite { blocklist_id, site }` gets `SiteAdded { already_blocked }`. It adds to protocol v1, so `v` stays 1. `site` is one bare host, a domain or an IP address, checked while it is decoded: no path, no wildcard, no address. Nothing in the message can remove a target, add an exception or rename a list, so the host doesn't have to judge what a changed list means.
- **The service decides, under its lock.** It reads the list, judges it with `keitora-core`'s `SiteMatcher` and stores it without letting go of the engine's lock, so two changes at once lose nothing. In this order, it refuses during a strict session; refuses what isn't a bare host; answers `not_found`; answers `already_blocked: true`, writing nothing, if the list's sites already block the whole host; and refuses the site if an exception would keep its home page open (`invalid`) or if the list is full (`too_many`). Otherwise it adds one site target at the end, and a session that isn't strict enforces it at once, as after any edit.
- **Every strict session refuses it, for every blocklist**, as it does every other edit. Adding only makes blocking stronger, but one rule for all edits is easier to explain and to check.
- **The host also forwards `list_blocklists`**, because the user chooses the list. It tells the extension the names of the lists, which any program of the user can already read from the pipe.
- **Only the popup may ask.** The worker answers its three questions (`keitora:blocklists`, `keitora:check-site`, `keitora:add-site`) only to the extension's own page at exactly `popup/index.html`, which isn't a web accessible resource, so no site can frame it. The block page gets no answer and causes no request.
- **The popup says why beforehand.** The worker judges the site and the chosen list with the matcher it already has, against the same table of cases as the service's tests. That is only a courtesy: an addition is sent once, whatever the check said, never repeated by itself, and the service's answer is what the popup shows.
- **No new browser permission.** The popup reads the active tab's address with the host access the extension already has. It takes only the host, and the host reaches the service only when the user presses the button.
- **A leading `www.` is dropped, except before a shared domain**, one that others have their sites under: `www.gov.uk` stays, because `gov.uk` would block every `*.gov.uk` ([#358](https://github.com/CornelioDev/keitora/issues/358)). A shared domain is a generic category under a country code (`co.uk`, `gob.mx`) or one on a short list (`github.io`), both in `extension/src/popup/site.ts`. The rule has limits both ways: a shared domain it doesn't cover still loses its `www.`; and a site whose own name is a category word, such as `net.hr`, keeps it, so only `www.net.hr` and its subdomains are blocked. The popup always shows the site before it is added.

## Alternatives considered

- **Forward `upsert_blocklist`, with checks in the host**: the host would have to compare the whole list with the stored one to tell an addition from any other edit, and the list could change between the read and the write.
- **Open the desktop app with the site filled in**: it takes the user out of the browser, which is what the task avoids, and the app may not be running.
- **A context menu on the page**: it needs the `contextMenus` permission, and has no place to choose a list or to say why the site can't be added.
- **The [Public Suffix List](https://publicsuffix.org) to recognize shared domains**: complete, but it would be the extension's first runtime dependency and need regular updates, for a site the user sees before adding it.

## Consequences

- A compromised or changed extension can add sites to any list until it has 500 targets, also a single label such as `com`, which covers every site under it. It can't remove anything or weaken a session. The user undoes it in the desktop app, but not while a strict session runs, and a strict session started with such a list enforces it to the end. Any program of the user can already do as much, and more, through the pipe.
- The desktop app saves whole lists, built from the copy it shows. It reads that copy again after each `blocklist_changed`, and its dialogs hold none of their own, so a dialog left open doesn't undo an addition. An edit saved before the app has read the list again (50 ms, plus the read) does replace the added site. That race is older than this request, as two clients that edit the same list always had it, and the site can be added again.
- An older host answers `not_permitted` and an older service `malformed`. The popup then says that the lists can't be read or that the site can't be added, and nothing else changes.
- If the answer to an addition is lost, the popup says that the site can't be added although it may have been. Trying again is safe: the service answers that the list already covers it.
- The popup's check reads the whole list each time one is chosen.
