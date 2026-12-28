# 0030 — Hold browser policies during website sessions, with recorded originals

- **Status:** Accepted, extended by [ADR-0038](0038-judge-a-found-data-folder-and-report-refusals-in-the-event-log.md) (no new browser profile)
- **Date:** 2026-12-23

## Context

ADR-0028 and ADR-0029 make sure Chrome, Edge and Brave run the extension during a session that blocks a website, but windows where the extension doesn't run stay open: incognito, InPrivate, Brave's private and Tor windows, and guest windows. A user-level native messaging host under HKCU is found before the machine one, so a standard user can answer the extension with an empty list (#238). With developer tools the extension's rules can be removed, and Edge can reload a page in IE mode (#269). Each browser has an enterprise policy that closes each of these, read from `SOFTWARE\Policies` in the registry.

These policies are machine-wide, and some of them break things the user relies on outside sessions, such as the native messaging hosts of password managers. Administrators may already have set some of them.

## Decision

- **Session values, held only while needed.** While the active session's phase isn't idle and its blocklist has a website target, breaks included, the service sets these REG_DWORD values under `HKLM\SOFTWARE\Policies\{Google\Chrome, Microsoft\Edge, BraveSoftware\Brave}`:
  - `IncognitoModeAvailability = 1` (Chrome, Brave) and `InPrivateModeAvailability = 1` (Edge);
  - `TorDisabled = 1` (Brave);
  - `BrowserGuestModeEnabled = 0`, `NativeMessagingUserLevelHosts = 0` and `DeveloperToolsAvailability = 0` (all three);
  - `InternetExplorerIntegrationReloadInIEModeAllowed = 0` (Edge).

  It puts them back when that condition stops holding. Breaks don't lift them, so browsers aren't toggled every few minutes.
- **Never loosen.** A value that already meets its target is left alone and stays after the session. `DeveloperToolsAvailability = 2` also meets the target.
- **Recorded originals.** Before its first change to a value, the service records the value's earlier state, absent or type and data, under `HKLM\SOFTWARE\Keitora\BrowserPolicies`. It never overwrites a record, so after a crash it can't mistake its own values for the originals. Restoring only walks the compiled-in table of values, and forgets a record only once its value is back. Users can't write under `HKLM\SOFTWARE`.
- **Fail closed at start.** Nothing is applied or restored until the engine knows the session. Leftovers are then restored, or the values are kept for a restored website session, never both. Failures never refuse, stop or shorten a session: they are logged and retried every 30 seconds. A service stop leaves the values as they are.
- **Group Policy refresh.** Chromium on Windows reloads policies on a Group Policy notification or every 15 minutes, not when the registry changes. So after each change under HKLM the service calls `RefreshPolicyEx(TRUE, RP_FORCE)`, on a thread of its own.
- **Force-install list.** It is permanent, not session-scoped: an `<id>;<update url>` entry under each browser's `ExtensionInstallForcelist`, from compiled-in store ids. Those ids are empty until the extension is published (T-6.3), so nothing is written yet.
- **Where.** The installed service writes HKLM. `--console` writes under `HKCU\Software\Keitora-dev`, or `KEITORA_DEV_POLICY_ROOT` in debug builds. No browser reads those roots, and no client message reaches any of this.

## Alternatives considered

- **Permanent policies while Keitora is installed:** simpler, with no timing and no records, but it disables private windows, guest windows and every user-level native messaging host on the machine for good.
- **The extension refusing to report unless allowed in incognito** (`isAllowedIncognitoAccess`): it needs no admin and no policy, but it doesn't cover guest windows, Tor, the HKCU host or developer tools, and it asks every user to change an extension setting.

## Consequences

- The values apply to every account on the machine during one user's website session, and turn off HKCU native messaging hosts, password managers' included (#271).
- The native messaging host must be registered under HKLM (T-6.1): with the dev host in HKCU only, an installed service would end the browsers in every website session. Uninstalling must restore the recorded values and remove the forcelist entries and `HKLM\SOFTWARE\Keitora` (#272).
- A private window already open when the session starts may stay open, since the policies only stop new ones. Developer tools are protected only for a force-installed extension, which arrives with T-6.3.
- Tests can't write HKLM, so the refresh was checked by hand on 2026-12-23 with an elevated script and Chrome for Testing 161: a value written to the registry did not show in a running browser within 30 s, and showed 1 s after `RefreshPolicyEx`. Edge and Brave share Chromium's policy loader, and weren't tested, to keep the maintainer's own browsers out of it. Each refresh re-applies all computer Group Policy, which isn't rate-limited yet (#275).
- Restoring doesn't check whether an administrator changed a value during the session, and held values aren't re-asserted (#273). Chromium builds aren't covered (#274).
