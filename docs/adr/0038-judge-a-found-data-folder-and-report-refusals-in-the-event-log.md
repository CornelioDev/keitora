# 0038 — Judge a data folder the installer finds as the service does, roll back a failed installation's policies, and report refusals in the event log

- **Status:** Accepted
- **Date:** 2026-12-28
- **Revisits:** [ADR-0030](0030-browser-policies-held-during-website-sessions.md), [ADR-0032](0032-data-folder-acl-and-race-free-store-file-check.md) and [ADR-0035](0035-msi-with-wix-and-the-service-s-own-custom-actions.md)

## Context

The reviews of T-5.1, T-5.3 and T-6.1 left gaps that the first beta shouldn't have (T-6.10):

- `--prepare-install` trusted an existing `C:\ProgramData\Keitora` by its owner alone. A user could rename into its place a folder that Administrators own but users may change, with a `keitora.db` of theirs in it. The service then ran without its engine (#308).
- A new installation that failed after the service started could leave browser policies set, with no Keitora to take them back (#309).
- Nobody could see why the service refused its folder, or why the installer couldn't prepare it: a service's stderr goes nowhere, and Windows Installer keeps nothing of what a custom action prints (#285, #309).
- The folder came from the environment variable `ProgramData` (#310).
- A new browser profile has no extension, and another profile's extension kept the browser alive (#274).

## Decision

- **The installer judges a folder it finds with the service's own check of its store** (`StoreFiles::hold_trusted`), before it secures or changes anything. The folder, and then `keitora.db` and its `-journal`, `-wal` and `-shm`, are opened as themselves and judged from those handles.
  - **One difference: write access for a direct member of the local Administrators group is accepted.** File Explorer's **Continue** button gives the administrator who clicks it full control of the folder and all it holds, for good. The next upgrade would then have moved their history aside. The members are read by SID, so it works in any language and with no domain controller, and only when another account has write access. If they can't be read, the installation fails and nothing is moved. `Users`, `Everyone` and `Authenticated Users` never count, not even as members, and the owner must still be `SYSTEM` or Administrators. Once secured, the folder must pass the service's own check, which stays strict, or the installation fails.
  - **Refused for good:** the whole folder is renamed aside, unchanged. That is an owner other than `SYSTEM` or Administrators, a DACL that lets any other account write, a reparse point, a second hard link, a folder in a file's place, or a store file whose DACL keeps `SYSTEM` and Administrators from reading it.
  - **Not known:** anything else that can't be opened or read, such as a file that an antivirus or a backup is using, fails the installation with the reason. The folder isn't moved: losing sight of a good history is worse than installing again.
  - **Trusted:** the folder is kept, also if others may read it, and secured while the handles are still open. If only `logs` is refused, `logs` alone is renamed, with the folder still held.
  - At its start the service does as before: it refuses, and moves nothing.
- **One rollback custom action**, `CleanFailedInstall`, runs `--clean-uninstall` from the copy inside the MSI, for new installations only. A failed upgrade brings back the old version, which needs its policies.
  - It is scheduled right before `StartServices`. A rollback goes backwards, so it first undoes `StartServices`, which stops the service, then runs this, and only then removes the service. If the service were still stopping, it wouldn't set the policies again: it only does so when a session starts to need them.
  - **`--clean-uninstall` does nothing while the uninstall guard is there** ([ADR-0036](0036-uninstall-guard-in-the-registry-and-a-launch-condition.md)), or can't be read. A failed new installation can meet one, if the service restored a strict session or a client started one. That service refuses to stop ([ADR-0037](0037-refuse-stop-requests-and-run-in-safe-mode.md)), so it runs on without being installed, until the computer restarts. It still needs the guard and the policies, and takes them back itself when the session ends. This also covers the second case of #316.
- **What nobody would see otherwise goes to Windows' event log**, `Application`, with the source `Keitora`: why `--prepare-install` failed, every folder it moved aside, and why the service under the Service Control Manager refused its data folder, or to run at all. For a moved folder, the text has the old path, the new name and the reason. A failure to write it changes nothing, and the service writes a refused folder on a thread of its own.
  - **How to bring the data back** is there only if the reason is the folder's or a file's owner or permissions, never for a link, a second hard link or something that isn't what it should be. It says to do it only if Keitora or the administrator created the folder. The steps copy `keitora.db` and its journal with `robocopy /XJ`, which skips links. They change no permissions and go through no subfolder: `icacls /T`, on a planted folder, could follow a junction and change another tree. They delete the new store's files first, because `robocopy` can skip a file that is already there, and SQLite would then roll one database back with another one's journal. The new files belong to Administrators and inherit the folder's DACL.
  - **The source isn't registered.** Event Viewer shows a notice that it doesn't know the event, and then our text. In exchange there is no message file and no registry key to install or leave behind.
  - Clients still get `internal`: no new error code.
- **Windows says where ProgramData is** (`SHGetKnownFolderPath`), for the service and the installer's modes. Windows builds that path with the process's own `SystemDrive`, as we saw on Windows 11, so they refuse to go on unless it is the drive Windows is on. Console mode's folder is still `%LOCALAPPDATA%\Keitora-dev`. That call loads `shell32.dll`, so both first check that the DLL search was restricted to `System32`, and don't run if it wasn't.
- **Two more session values**: `BrowserAddPersonEnabled = 0` (Chrome, Brave) and `BrowserAddProfileEnabled = 0` (Edge).

## Alternatives considered

- **Take over a folder that others may write, by resetting its DACL.** Whoever wrote it before chose what is in it, such as another user's SID as a session's starter (ADR-0032).
- **Move the folder aside after any failure.** An antivirus scan at the wrong moment would then seem to delete the user's history.
- **Accept any administrator's write access, also through other groups.** It needs each account's full membership, which may need a domain controller.
- **Register the event source.** The text would show without the notice, but it needs a message file, and a key that a failed installation could leave.
- **A mode of its own for the rollback.** It would do the same as `--clean-uninstall`, which needed the guard's check anyway (#316).

## Consequences

- If someone who isn't a direct member of Administrators gets write access to the folder, and Keitora is installed before the service starts again, the folder is moved to `Keitora.moved-<digits>`, with everything in it. The service resets the DACL only when it starts, so that can be weeks later with Fast Startup, or never after an uninstallation. The event log says how to copy the data back. Two people can meet this through Explorer's **Continue**:
  - a standard user who types an administrator's password there, as the access goes to their own account;
  - an administrator only through another group, such as a domain's Domain Admins.
- A program that an administrator runs without elevation can use the access that **Continue** gave their account, and what it wrote in the folder is then trusted. The service trusts it too, as it only checks the store after resetting the DACL. An administrator's own programs can ask for elevation anyway.
- A user can still make an installation fail, by holding a planted folder open or denying everyone access to it. The event log now says why. They can also still make it hang (#286).
- A rename needs the folder's handles closed, so whoever may already change that folder could swap it in between. They would only have their own folder renamed, and the next round judges what is there.
- A failed new installation during a strict session leaves the policies and the guard if the computer restarts before the session ends. Installing Keitora again restores the session, which ends as usual.
- **Still open in #274:** a browser started with another `--user-data-dir`, or with `--profile-directory=<new name>`, which may create a profile although adding one is forbidden (**not verified**), a profile that was already there without the extension, both while an extension runs in another one, and Chromium builds, which read `SOFTWARE\Policies\Chromium`.
- **Not tested:** an installation that really fails after the service started (only the MSI's tables are checked), and the two new policies in real browsers. Both are for T-6.6.
