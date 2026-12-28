# 0037 — Refuse stop requests in strict sessions, run in Safe Mode, and check twice before the MSI stops the service

- **Status:** Accepted
- **Date:** 2026-12-28
- **Revisits:** [ADR-0033](0033-block-system-tools-in-strict-sessions.md), [ADR-0035](0035-msi-with-wix-and-the-service-s-own-custom-actions.md) and [ADR-0036](0036-uninstall-guard-in-the-registry-and-a-launch-condition.md)

## Context

The reviews of F5 left three ways out of a strict session that are too easy for a first release (T-6.9):

- The service accepted a stop request at any time, so `sc stop`, `Stop-Service` or the Services console ended the blocking (#298). It takes an administrator, but that is the usual daily account on a personal computer, and closing those tools by name (ADR-0033) seldom catches a command that is done in milliseconds.
- Windows didn't start the service in Safe Mode, which needs no administrator to reach (#297).
- The MSI looked for a strict session only at its start (ADR-0036). A dialog of Windows Installer can wait between that and the moment it stops the service, for as long as the user likes.

## Decision

- **During a strict session the service accepts no stop request**, breaks included. It reports `SERVICE_ACCEPT_SHUTDOWN` alone, so the Service Control Manager (SCM) refuses a stop itself, with error 1052. Shutting Windows down always works.
  - The status changes before a strict start is answered, before a restored session is served, and within a second of the session's end. The service's handler asks the engine again at each stop request and refuses one that slips through, with error 1061.
  - Until the engine has read the stored session, the uninstall guard of ADR-0036 decides. So a service whose store is broken stays stoppable if no strict session was active, and one whose stored session may be strict doesn't. A guard that can't be read counts as a strict session.
  - The handler registered with the SCM holds no data. `windows-service` 0.8 frees the handler after any stop request, refused or not, and would then use it after it was freed. A handler with data doesn't compile (`keitora_service::service`).
- **The service is registered for Safe Mode**, with and without networking: `HKLM\SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\Keitora` and `…\Network\Keitora`, with the default value `Service`. The MSI writes and removes them, and the service sets them again at every start ([ADR-0031](0031-service-asserts-its-own-start-and-recovery.md) does the same for its start and recovery). A failure is logged and changes nothing else.
- **The MSI checks again right before `StopServices`**, whenever a version is already installed: `keitora-service --check-uninstall`, deferred, as `SYSTEM`. It succeeds only if the guard is certainly absent. Otherwise the MSI fails and rolls back, with Windows Installer's own message instead of ours. In an upgrade, the old version's removal runs it, and its failure stops the upgrade.
- **That check and `--clean-uninstall` run from a copy of the service program inside the MSI**, so that a missing installed one, as when an antivirus takes it away, stops no repair or uninstallation. It is the same file, so what `just msi` checks of one holds for the other. Windows Installer runs it from its own folder, which only administrators can write. The program is now also linked with `/DEPENDENTLOADFLAG:0x800`, so that even the DLLs it imports come from `System32` only.

## Alternatives considered

- **Deny the stop right to Administrators in the service's security descriptor.** An administrator can put it back, a mistake there leaves a service nobody can manage, and it would also apply with no session.
- **Accept the stop and start again.** It leaves a gap with nothing enforced, and it would fight the SCM.
- **Refuse stops always.** The MSI and the user need to stop the service when no strict session is active.
- **Only a later check in the MSI.** The launch condition gives the clear message, before anything is touched.
- **Run the installed program for the second check.** Without it, Keitora couldn't be uninstalled.

## Consequences

- **An administrator can still end the process, suspend it, disable the service or delete it**, or delete the guard's value or the Safe Mode keys. A killed service is restarted within seconds and restores the session, but a disabled one isn't. This is a deterrent against impulse, not a barrier.
- **A repair now runs a program of ours as `SYSTEM`**, which ADR-0035 avoided. It reads one registry value, writes nothing and has no console.
- **The race of ADR-0036 shrinks** to the moment between the second check and the stop. If a session starts in it, the service refuses the stop. What Windows Installer does then isn't tested. We expect its error 1921, which an administrator may be able to ignore; the uninstallation would then go on while the service runs, until a restart. `--clean-uninstall` then leaves the guard and the policies alone ([ADR-0038](0038-judge-a-found-data-folder-and-report-refusals-in-the-event-log.md)).
- **Safe Mode isn't an escape, nor a full substitute.** Time there now counts toward the session. Group Policy's service isn't on Windows' list for Safe Mode, so the refresh after a policy change fails and is logged, and a running browser notices the change later. Windows Installer isn't on it either, so Keitora normally can't be uninstalled there. Someone who needs Safe Mode to repair Windows during a strict session finds its apps blocked there too.
- CI's `Installer` job tests the refused stop, the second check, the keys and an uninstallation without the program, on an installed service. Safe Mode itself is tested by hand (SM-43).
- The copy inside the MSI must be signed too (T-6.2), and makes the MSI larger.
