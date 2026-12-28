# 0035 — One MSI, built with WiX 6, whose custom actions are the service's own

- **Status:** Accepted, extended by [ADR-0037](0037-refuse-stop-requests-and-run-in-safe-mode.md) (a third custom action, and a copy of the program inside the MSI)
- **Date:** 2026-12-28

## Context

Keitora is a desktop app, a Windows service that runs as `SYSTEM` and a native messaging host. Installing them by hand left several things open (T-6.1):

- A standard user can create `C:\ProgramData\Keitora` before the installation. The service refuses such a folder ([ADR-0032](0032-data-folder-acl-and-race-free-store-file-check.md)) and runs without its engine until an administrator steps in (#9).
- A service stopped in the middle of a website session leaves its browser policies set, and nothing would take them back once Keitora is gone (#272, [ADR-0030](0030-browser-policies-held-during-website-sessions.md)).
- The host must be registered under `HKEY_LOCAL_MACHINE`: during website sessions the browsers start no other.
- The programs imported `VCRUNTIME140.dll`, which Windows doesn't ship and which the loader resolves before `main` can restrict the DLL search (#300).

An installer also runs as `SYSTEM`, so whatever it runs is attack surface.

## Decision

- **WiX 6.0.2**, pinned in `installer/.config/dotnet-tools.json`, from nuget.org only (`installer/nuget.config`). The roadmap said v4, but v4 and v5 are out of security support, v6 is supported until 2027-02, and v7 doesn't build without accepting an EULA. v6's maintenance fee concerns revenue-generating use, which Keitora has none of.
- **One MSI**, per machine, x64, in `Program Files\Keitora`: the three programs, a manifest per store with that store's extension id, the licences and a Start menu shortcut. `just msi` checks both ids, builds the release programs, packages them and runs WiX's validation (ICE). It suppresses ICE43 and ICE57, which want a shortcut's component to belong to one user, and ICE61, which warns about replacing an equal version. No WiX extension, dialog or DLL is used. The MSI's few messages of its own are in English and Spanish in the same text, as there is one MSI for every language.
- **Two custom actions, both the installed service program**, deferred and not impersonated (`keitora_service::setup`):
  - `--prepare-install`, after the files are copied and before the service starts, on a new installation or an upgrade (`NOT Installed`). It renames what the service would refuse to `<name>.moved-<16 hex digits>`, in the same folder: never followed, changed or deleted, and never over something else. In a trusted folder with a bad `logs`, only `logs` moves, so the history stays. If it fails, the installation is rolled back. It doesn't run on a repair, so a repair runs no program of ours as `SYSTEM`; the service secures its folder at every start anyway.
  - `--clean-uninstall`, after the service stops and before its files go, only when the user uninstalls (`REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE`). It puts back the recorded policies, removes the force-install entries the service added, deletes `HKLM\SOFTWARE\Keitora` and asks for a Group Policy refresh. If it fails, the uninstallation goes on and the records stay.
- **Release builds of the service have no console**: they use the Windows GUI subsystem. Windows Installer can show the console of a program it runs as `SYSTEM` on the user's desktop, where its window is a known way to start programs as `SYSTEM`, and a user could hold it open with an opportunistic lock on a planted `Keitora`. Leaving the console once started isn't enough, as the window exists by then. Messages still reach a redirected stderr, but a terminal shows none. Debug builds keep the console for `--console`. `just msi` refuses to package a service program with another subsystem.
- **The service records which force-install entries it adds**, under `HKLM\SOFTWARE\Keitora\ForceInstallEntries`. An identical entry that was already there is the administrator's and stays. An entry that can't be recorded isn't added.
- **Data is kept on uninstall**: `C:\ProgramData\Keitora` and whatever was moved aside. Installing again finds the blocklists, the history and a running session.
- **Upgrades** remove the old version first, inside the new one's transaction (`afterInstallInitialize`), so that a failure rolls back to it. A newer installed version is refused. Windows Installer compares only three numbers, so every pre-release of a version equals the next one and the release: an equal version is replaced, and going back to an earlier beta of the same version isn't refused.
- **The service is Automatic, not delayed.** Its restarts after a failure are left to the service, which sets them at every start ([ADR-0031](0031-service-asserts-its-own-start-and-recovery.md)). WiX's `util:ServiceConfig` is a DLL custom action, and Windows Installer's own `MsiServiceConfigFailureActions` table has a reputation for failing, which we didn't test.
- **WebView2** missing is a launch condition with a link, checked only on installation. Nothing is downloaded.
- **Static C runtime** (`+crt-static` in `.cargo/config.toml`), for every build of the workspace, so that tests run what ships. `just msi` refuses to run with `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS` or `CARGO_BUILD_TARGET` set, which would change what it packages.

## Alternatives considered

- **Tauri's bundler.** It packages the app; the service, the host and their clean-up would still be custom WiX, on the WiX version Tauri picks.
- **Leave the refused folder to the administrator.** Any standard user could leave a fresh installation enforcing nothing.
- **Take the planted folder over, or delete it.** Its owner may hold handles into it, and it may hold someone's files, such as a console run's (#190).
- **PowerShell or DLL custom actions.** More code as `SYSTEM`, outside what this repository tests.
- **Remove the data on uninstall, or ask.** Losing the history is worse than leaving a folder, and asking needs dialogs, which bring DLL custom actions.

## Consequences

- **Known limitation:** a standard user can still plant `C:\ProgramData\Keitora` with a DACL that denies everyone, or hold it open without sharing deletion. Neither can be renamed, so the installation fails and rolls back, leaving the folder for an administrator to remove. With an opportunistic lock on what they planted, they can also make the installation hang rather than fail, for as long as they hold it ([#286](https://github.com/CornelioDev/keitora/issues/286)).
- **Known limitation:** a folder is trusted by its owner. If a user can rename an existing folder owned by `SYSTEM` or Administrators to `C:\ProgramData\Keitora`, `--prepare-install` keeps it with what it holds, and the installation can still end with a service that runs without its engine and enforces nothing. This is tracked in #308.
- Uninstalling during a strict session is refused by the guard of T-5.5 ([ADR-0036](0036-uninstall-guard-in-the-registry-and-a-launch-condition.md)), with no other custom action.
- CI's `Installer` job installs and uninstalls the MSI for real. A real upgrade from one version to another is only checked in the MSI's tables, and stays for T-6.6.
- The static C runtime gets its security fixes from the Visual Studio that builds a release, not from Windows Update.
- WiX must move to a supported version before 2027-02.
- "Launch at login" is a value of each user's `HKCU`, which a per-machine uninstallation leaves behind.
