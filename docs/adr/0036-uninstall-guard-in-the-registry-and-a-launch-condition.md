# 0036 — The uninstall guard: a registry value and a launch condition

- **Status:** Accepted, extended by [ADR-0037](0037-refuse-stop-requests-and-run-in-safe-mode.md) (a second check)
- **Date:** 2026-12-28

## Context

Uninstalling Keitora ends a strict session at once, and it takes two clicks in Settings. A repair, a change or an upgrade stops the service for a while too. The MSI of [ADR-0035](0035-msi-with-wix-and-the-service-s-own-custom-actions.md) must refuse all of them while a strict session is active (T-5.5), before it touches anything and also when the service is stopped. Refusing by mistake is bad too: it leaves a user who can't remove a program.

## Decision

- **The service publishes the state.** While a strict session is active, breaks included, `HKLM\SOFTWARE\Keitora` has the `REG_DWORD` `StrictSessionActive`, set to 1 (`keitora_service::uninstall_guard`). Otherwise the value doesn't exist. Only administrators and `SYSTEM` can write there.
  - It is set before the start is answered and before a restored session is served, and removed by the tick that finds the session over, or at a start without one. It is written outside the engine's lock.
  - It stays when the service stops or crashes, and while the service can't read its stored session, which may be a strict one. If the session reads but the core engine refuses it, the engine starts idle ([ADR-0019](0019-restore-a-session-after-a-restart-and-fail-closed.md)), so the value goes.
  - It depends only on the engine's session, never on what a client sent. A failed write is logged and tried again every second, and neither refuses nor ends the session.
- **The MSI reads it in a launch condition.** A registry search puts the value in a secure property, and one condition refuses everything but a first installation, where neither this version nor an earlier one is found. `LaunchConditions` runs before `InstallInitialize`, `RemoveExistingProducts` and `StopServices`, at every UI level. The message is in English and Spanish.
- **Skipped searches are refused.** `SECONDSEQUENCE=1` is Windows Installer's own mark that the user interface has already searched. On a command line it makes every search be skipped, at every UI level. So the MSI also searches for a value that every Windows has (`CurrentBuild`): if `SECONDSEQUENCE` is set and that value wasn't found, nothing was searched, and it refuses.
  - This can't refuse a legitimate run. With no or a basic interface, Windows Installer doesn't set the mark. With a reduced or full one, it sets it only for the elevated part, after the interface has searched, and hands over both secure properties. An old version being replaced runs in an installation of its own, which doesn't inherit the mark and searches again. We checked this in Windows Installer's logs, at the four UI levels, with packages made to always fail; for the last point, with a nested installation instead of a real upgrade.

## Alternatives considered

- **A custom action that asks the service over the pipe.** It adds code that runs during an uninstallation, and gives no answer when the service is stopped, which is the first thing to try.
- **A custom action that reads the store.** It works with the service stopped, but it opens SQLite as `SYSTEM` from the installer, must know the snapshot's format, and still needs an answer for a store that can't be read.
- **Hiding the uninstall entry, or `ARPNOREMOVE`.** `msiexec /x` still works, and the entry would have to come and go with each session.
- **Refusing `SECONDSEQUENCE` by UI level.** It leaves the reduced and full interfaces open, where the mark is also legitimate.

## Consequences

- **With the service stopped the refusal lasts**, as a session's time runs only while the service does. The message says so: start the service and let the session end.
- **Accepted limitation:** an administrator can delete the value, edit the MSI or pass it made-up properties. As with stopping the service, this is a deterrent against impulse, not a barrier.
- **If the service can't start any more**, or can't read its store, nothing removes the value. An administrator does, elevated, and can then repair or uninstall: `reg delete HKLM\SOFTWARE\Keitora /v StrictSessionActive /f`.
- **Race:** the launch condition doesn't see a strict session that starts after it and before the service is stopped. That time has no limit: the UAC prompt and Windows Installer's own dialogs, such as the one about files in use, wait for the user in it. So the MSI checks again right before it stops the service ([ADR-0037](0037-refuse-stop-requests-and-run-in-safe-mode.md)). The data is kept, so installing again restores the session.
- If Keitora is gone but the value was left behind, a new installation is allowed, and the service's first start removes it.
- The name of the key and value are in `installer/keitora.wxs` and in the service, and the tests compare them.
- CI's `Installer` job checks the refusals on an installed service. A real upgrade during a strict session stays for T-6.6.
