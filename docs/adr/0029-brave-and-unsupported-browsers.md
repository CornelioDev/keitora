# 0029 — Support Brave, and end unsupported browsers at once

- **Status:** Accepted
- **Date:** 2026-12-22

## Context

ADR-0028 ends Chrome or Edge when it has no active extension during a session that blocks a website. Any other browser opened sites freely, so the website blocklist was one click from being bypassed. T-4.7 closes that by treating browsers the extension doesn't cover as blocked apps.

Brave runs the same extension: on Windows it reads Chrome's `HKCU\Software\Google\Chrome\NativeMessagingHosts` key, so the host registered for Chrome serves it too. Before this decision the service refused Brave's `report_extension` (not one of its browsers), and the maintainer uses Brave daily, so treating it as unsupported would close a browser in which sites are already blocked.

## Decision

- **Brave is a third supported browser.** `keitora-ipc` gains `Browser::Brave` (`"brave"` on the wire) and `Browser::ALL = [Chrome, Edge, Brave]`; `extension_status` and `extension_status_changed` always list the three in that order. The service identifies `brave.exe` from the process tree exactly as ADR-0028 identifies Chrome and Edge, and gives it the same heartbeat, 15 s grace and ending (block event target "Brave"). The desktop app shows a third row. The protocol version stays 1.
- **Unsupported browsers.** `keitora_service::extension::UNSUPPORTED_BROWSERS` is a fixed list of (lowercase image file name, display name): Firefox, Opera, Vivaldi, Waterfox, LibreWolf, Floorp, Zen, Pale Moon, Mullvad Browser, Thorium, Arc, SeaMonkey and Internet Explorer. While what the session blocks now includes a website target (the same condition as ADR-0028), the monitor ends the session starter's processes with one of those names, in any folder and in any letter case, as soon as it sees them: no grace, since no extension can ever be active in them. The owner, protected and PPL rules are those of app targets; each process gives one block event of kind app named with the display name. Sessions that block only apps, breaks that don't block and idle never touch them.
- **Never ended:** `msedgewebview2.exe`, which runs Keitora's own window and other apps.
- **Development:** `KEITORA_DEV_BROWSER_EXE_PREFIX` (debug `--console` only) applies to `brave.exe` and to every unsupported name, and a real name without the prefix is then never matched, so tests never end a real browser.

## Alternatives considered

- **Brave as unsupported**: would end a browser that already enforces sites, and the maintainer's daily one.
- **A grace for unsupported browsers**: nothing can make them compliant, so waiting only gives free browsing time.
- **Ending them in every session**: a session that blocks only apps has no reason to forbid a browser (as in ADR-0028).
- **Matching by path or publisher signature**: more precise, but install folders vary (per-user, Store packages, portable builds) and signatures need Win32 work in `keitora-sys`; file names are consistent with ADR-0028 (#259).

## Consequences

- A browser outside the list, or a renamed copy, is neither ended nor identified (#259); generic names such as `arc.exe` and `zen.exe` would end an unrelated program of the starter's during a website session.
- Brave's private and Tor windows stay open while a normal Brave window keeps the extension active, until T-5.1 sets Brave's own policies under `HKLM\SOFTWARE\Policies\BraveSoftware\Brave` (#266).
- Adding an enum value to a server-to-client message is additive only for readers shipped with the writer: an older desktop app would fail to decode `extension_status`. That holds today because the app and the service ship in one installer; a future reader that may lag the service needs an unknown-value fallback first.
