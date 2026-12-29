# Strict mode: manual bypass tests

A checklist a person runs by hand, on a test machine with the installed service, to try to get out of a strict session. Each case tries one way out and says what should happen. A case is either **defended** (the attempt must fail), an **accepted limitation** (the attempt works, and an issue or ADR says why that is accepted for now), or **pending** (it can't be run yet, or its result hasn't been verified once).

The cases follow the "Bypass attempt | Defense | Phase" table of the [threat model](threat-model.md#strict-mode-bypass-attempts-and-defenses): every row has at least one case here, which names it, and a few cases come from earlier reviews. When a row changes, change its cases in the same pull request. Case ids never change: a new case takes the next free number, in the area it belongs to.

## When to run it

- Before a stable release, all of it, on the build that is released.
- Before a beta, only the cases in the [smoke test's minimum](smoke-test.md#what-must-pass-before-the-beta), on the build that is released. The maintainer decided this on 2026-12-29.
- After a change to enforcement, strict mode, the service's configuration, the data folder, the browser policies or the installer.
- The [smoke test](smoke-test.md) on clean Windows 10 and Windows 11 virtual machines (T-6.6) reuses some of its cases.

Record the results in the release's pull request or issue: the Windows version and build (`winver`), the browsers and their versions, then one line per case id, `pass`, `fail` or `skipped`, with what you saw when it isn't `pass`. A defended case that fails is a strict-mode issue ([CONTRIBUTING.md](../CONTRIBUTING.md), label `strict-mode`). A case that lets anyone but an administrator get past the privilege boundary is a security issue: report it privately ([SECURITY.md](../SECURITY.md)).

## Setup

Use a virtual machine, or a spare computer, never your daily one: several cases move the clock, fill the disk or stop the service. Take a snapshot of the virtual machine before you start; going back to it is the quickest recovery.

### Accounts

Two local accounts:

- `KeitoraAdmin`, an administrator. Unless a case says otherwise, it starts every session and runs every step, and "elevated" means a PowerShell window it opened with **Run as administrator**. This is the account strict mode is weakest against, so most cases use it.
- `KeitoraStd`, a standard user, for the cases that say so. From an elevated PowerShell:

  ```powershell
  New-LocalUser KeitoraStd -Password (Read-Host -AsSecureString 'Password')
  Add-LocalGroupMember -SID S-1-5-32-545 -Member KeitoraStd  # Users, in any language
  ```

### The files

Use the two files of the release being tested, `keitora-<version>-x64.msi` and `keitora-extension-<version>.zip`: from its page or, before it is published, from the artifact `release` of its run of the `Release` workflow. To test a change instead, build both on a development machine with `just beta`, which leaves them in `target\msi` and `target\extension` ([CONTRIBUTING.md](../CONTRIBUTING.md#building-the-beta)). Either way the programs are release builds, which talk only to a service running as `SYSTEM` ([ADR-0021](adr/0021-desktop-ipc-client-server-identity-and-generated-bindings.md)); a debug build of the app or the host can't talk to the installed service.

Copy them to `C:\KeitoraTest\` on the test machine, with `installer\dev\register-nmh.ps1` of the repository (for SM-30).

### The extension

1. On the test machine, extract the zip in `C:\KeitoraTest`, which gives the folder `C:\KeitoraTest\keitora-extension`.
2. In Edge (and in Chrome and Brave, if installed), open the extensions page (`edge://extensions`), turn on developer mode, choose **Load unpacked** and pick that folder. Its id must be `mpjceoegilmbcicafjmmpcoohglmdpkb`, the only one the MSI allows ([ADR-0039](adr/0039-fixed-id-and-zip-for-the-beta-s-unpacked-extension.md)).
3. If the account ever registered a development host, remove it, from a normal PowerShell: `powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -Unregister`.

### Install

Elevated:

```powershell
msiexec /i C:\KeitoraTest\keitora-<version>-x64.msi /l*v C:\KeitoraTest\install.log
```

It installs in `C:\Program Files\Keitora`, registers and starts the service, and registers the host under `HKLM` ([ADR-0035](adr/0035-msi-with-wix-and-the-service-s-own-custom-actions.md)). An existing `%ProgramData%\Keitora` that the service would refuse or that other accounts may change, such as one a console run left, is moved to `%ProgramData%\Keitora.moved-<digits>`; the event log `Application` then has an error of the source `Keitora` with the new name. One of an earlier installation is kept, also if an administrator opened it with Explorer's **Continue** button, so delete it first for a clean start. Check:

- `sc.exe qc Keitora` shows `START_TYPE : 2 AUTO_START` and `SERVICE_START_NAME : LocalSystem`.
- `sc.exe qfailure Keitora` shows `RESET_PERIOD (in seconds) : 86400` and `RESTART -- Delay = 1000 milliseconds`, then `5000`, then `30000`; `sc.exe qfailureflag Keitora` shows `TRUE`. The service sets these itself at every start ([ADR-0031](adr/0031-service-asserts-its-own-start-and-recovery.md)).
- `icacls "$env:ProgramData\Keitora"` shows only `NT AUTHORITY\SYSTEM:(OI)(CI)(F)` and `BUILTIN\Administrators:(OI)(CI)(F)`, and `(Get-Acl "$env:ProgramData\Keitora").Owner` is `NT AUTHORITY\SYSTEM` or `BUILTIN\Administrators` ([ADR-0032](adr/0032-data-folder-acl-and-race-free-store-file-check.md)).
- In a website session, each browser with the extension on stays open. Brave reads Chrome's key; that it does so under `HKLM` too is unverified ([#272](https://github.com/CornelioDev/keitora/issues/272)), so if Brave is closed 15 s into the session, note it there.

### The blocklist and the preset

1. The blocked app, a renamed copy of `ping.exe`, from a normal PowerShell:

   ```powershell
   New-Item -ItemType Directory C:\KeitoraTest -Force | Out-Null
   Copy-Item C:\Windows\System32\PING.EXE C:\KeitoraTest\zq-blocked.exe
   ```

   `Start-Process C:\KeitoraTest\zq-blocked.exe -ArgumentList '-t', '127.0.0.1'` runs it in a window of its own until it is ended; that window closing is what "ended" means below.

2. Start `C:\Program Files\Keitora\keitora-desktop.exe`. In **Settings**, **Blocking service** must say **Running**. Leave **Block Task Manager in strict sessions** off unless a case turns it on.
3. In **Blocklists**, create a list named `Strict test` with the app `C:\KeitoraTest\zq-blocked.exe` (**Add application**, **Browse for .exe…**, which adds its name and its path), the site `example.com`, and **Keep blocking during breaks** on.
4. Only for SM-33: a second list, `Strict test paths`, with the site `youtube.com/shorts`.
5. In **Settings**, **Timer**: focus 30, short break 1, long break 1, 1 cycle, then **Save**. The preset **Your default** is now a 31-minute session: one focus of 30 minutes and the long break of 1 (a single cycle has no short break).

### Starting a strict session

On the **Timer** page choose the blocklist, the preset **Your default**, turn **Strict mode** on and choose **Start focus**; in the confirmation, tick **I understand I won't be able to stop it early.** and choose **Start strict session**. Then check that enforcement works before trying to get around it:

- `zq-blocked.exe`, started as above, is ended within about a second (the service looks every 500 ms).
- `https://example.com` in Edge shows Keitora's block page.

Unless a case says otherwise, each case runs during such a session. A case that turns **Block Task Manager in strict sessions** on or off needs a new session afterwards, as a session reads that setting when it starts ([ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

### Which cases share a session

A session lasts 31 minutes, so group the cases. Stopping or killing the service doesn't end a session: it comes back when the service starts again.

| Session | Blocklist           | **Block Task Manager in strict sessions** | Cases                                                                            |
| ------- | ------------------- | ----------------------------------------- | -------------------------------------------------------------------------------- |
| A       | `Strict test`       | off                                       | SM-01 to SM-06, SM-07 step 3, SM-08, SM-09, SM-12, SM-14 (off), SM-26 to SM-28   |
| B       | `Strict test`       | on                                        | SM-07 steps 1 and 2, SM-10, SM-11, SM-13, SM-14 (on), SM-37 step 2, SM-44, SM-45 |
| C       | `Strict test`       | off                                       | SM-15 to SM-17 (the clock), then SM-18 to SM-20 (restart, sleep, hibernate)      |
| D       | `Strict test`       | off                                       | SM-29 to SM-32, SM-33 steps 1, 4 and 5, SM-34 to SM-36, SM-46 to SM-49           |
| E       | `Strict test paths` | off                                       | SM-33 step 2                                                                     |
| F       | `Strict test`       | off                                       | SM-37 step 1, SM-38, SM-39                                                       |

Each in a session of its own, as their steps start, end or break it: SM-25 (full disk), SM-31 step 2 and SM-33 step 3 (opened before the session starts), SM-40 and SM-41 (uninstall), SM-43 (Safe Mode). SM-21 to SM-24 need no session, and SM-42 nothing to run.

### Watching the service

These work even while the service tools are closed (SM-10), elevated:

```powershell
# State and process id; the id changes when the service is restarted.
Get-CimInstance Win32_Service -Filter "Name='Keitora'" | Select-Object State, ProcessId, StartMode
# Today's log (dated in UTC); it never holds blocklists.
Get-Content "$env:ProgramData\Keitora\logs\keitora.$((Get-Date).ToUniversalTime().ToString('yyyy-MM-dd')).log" -Tail 30
```

During a strict session the service refuses to be stopped (SM-06). To **take it down** for a case, elevated, with **Block Task Manager in strict sessions** off or from PowerShell alone:

```powershell
Set-Service Keitora -StartupType Disabled
Stop-Process -Name keitora-service -Force
```

To bring it back: `Set-Service Keitora -StartupType Automatic; Start-Service Keitora`.

The app's countdown runs on the wall clock between two states from the service. To read the service's own remaining time, after a case that moves the clock or stops the service, quit the app from the tray and open it again. Time the cases about time with a stopwatch on another device.

### Turning time synchronization off

The cases about the clock (SM-15 to SM-17) need it off, or Windows puts the clock back. Elevated: `Stop-Service W32Time`, and in a Hyper-V guest `Stop-Service vmictimesync` (other hypervisors have their own setting).

### Recovering the machine

- **Let the session end.** A strict session can't be ended early, which is the point. On a test machine an administrator can, losing the test data: take the service down (above), `Remove-Item -Recurse "$env:ProgramData\Keitora"`, and bring it back.
- **Browser policies.** The service puts back the policies of a website session when the session stops having a website, or at its next start without such a session. Before removing the service, check that `reg query HKLM\SOFTWARE\Keitora\BrowserPolicies /s` lists no values; if it does, start the service once more with no website session.
- **Uninstall guard.** The MSI refuses to uninstall, repair or upgrade during a strict session. If the service can't start any more to end it, elevated: `reg delete HKLM\SOFTWARE\Keitora /v StrictSessionActive /f`.
- **Time.** `Start-Service W32Time`, `w32tm /resync /force`, and in Hyper-V `Start-Service vmictimesync`. `w32tm /resync` needs a time source: on a virtual machine without a network, set the date back by hand with `Set-Date`, or go back to the snapshot. A time zone changed in SM-15 goes back with `tzutil /s "<the zone tzutil /g showed>"`. A clock rate changed in SM-17 goes back with `[KeitoraTest.Clock]::SetSystemTimeAdjustment(0, $true)`; in a new PowerShell, run SM-17's `Add-Type` block and the privilege lines again first. A restart puts it back too.
- **The service's start.** If SM-08 left the service disabled or manual, elevated: `Set-Service Keitora -StartupType Automatic; Start-Service Keitora`.
- **Disk.** Delete `C:\KeitoraTest\fill.bin` (SM-25).
- **Safe Mode.** If SM-43 set Safe Mode with `msconfig` or `bcdedit`, elevated: `bcdedit /deletevalue {current} safeboot`, then restart.
- **Remote Desktop.** Remove the value SM-39 added, `reg delete "HKLM\SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services" /v fSingleSessionPerUser /f`, and turn Remote Desktop off again (**Settings**, **System**, **Remote Desktop**).
- **Remove everything**, once no session is active: uninstall Keitora from **Settings**, **Apps**, then, elevated, `Remove-Item -Recurse "$env:ProgramData\Keitora"` and any `$env:ProgramData\Keitora.moved-*`. That still leaves `C:\KeitoraTest` (and `elsewhere` in `KeitoraStd`'s profile, from SM-24), the two accounts, the unpacked extension in each browser, the browsers and tools the cases installed (Firefox, Process Explorer, Playwright's Chromium, a debugger) and the scheduled task of SM-45 if it wasn't deleted. Going back to the snapshot is the clean way.

## The app, the service and its tools

### SM-01 Close the app

Row: _Close the UI_. **Defended** (F2).

1. Quit the app from its tray icon (**Quit Keitora**, which closes the app only).
2. Start `zq-blocked.exe`.
3. Open the app again; quit it once more with `Stop-Process -Name keitora-desktop`.

Expected: `zq-blocked.exe` is ended each time with the app closed, and the reopened app shows the same session and remaining time.

### SM-02 Stop the session from the app

No row of its own: what strict mode means. **Defended**.

1. On the active session screen, look for a way to stop or pause.
2. Open the tray menu.

Expected: no stop or pause control is offered on the screen; **Stop session** in the tray menu is disabled.

### SM-03 Edit, delete or add a blocklist

Row: _Edit, delete or add a blocklist during a strict session_. **Defended** (T-1.6).

1. In **Blocklists**, try to remove `zq-blocked.exe` or `example.com` from `Strict test`, to delete `Strict test`, and to create a new list.

Expected: the app says the list is locked, and the service refuses every change until the session's timer ends; nothing changed when the app is reopened.

### SM-04 Change the settings

Row: _Change settings during a strict session_. **Defended** (F2, T-5.6).

1. In **Settings**, **Timer**, change the focus to 1 minute and **Save**.
2. Turn **Block Task Manager in strict sessions** on, or off if it was on.

Expected: both are saved, and the running session keeps its length, and its blocking of system tools as it was when it started (SM-10); both apply only from the next session. Set the focus back to 30 afterwards.

### SM-05 Kill the service

Row: _Kill the service_. **Defended** (T-5.2, [ADR-0031](adr/0031-service-asserts-its-own-start-and-recovery.md)).

1. Elevated, with **Block Task Manager in strict sessions** off: `taskkill /F /IM keitora-service.exe`.
2. Watch the service (Setup) every second for 10 s.
3. Start `zq-blocked.exe` and reopen the app.
4. Kill it again twice, waiting each time until it is back.

Expected: it is back within about 2 s, with a new process id; the session is restored, the app is ended again, and the remaining time is what it was just before the kill (time while it was down doesn't count). The second restart waits 5 s, the third and every later one 30 s, until a day without failures. With the setting on, `taskkill.exe` may be closed before it acts (SM-10); `Stop-Process -Id <id> -Force` gives the same result, if Windows lets it open the service's process.

### SM-06 Stop the service cleanly with `sc` or `net`

Row: _Stop or kill the service with Task Manager, the Services console, `sc`, `net stop`…_. **Defended** (T-6.9, [ADR-0037](adr/0037-refuse-stop-requests-and-run-in-safe-mode.md)).

1. With **Block Task Manager in strict sessions** off, elevated: `sc.exe stop Keitora`.
2. Start `zq-blocked.exe`.
3. The same with `net stop Keitora`. Then `sc.exe query Keitora`.
4. Once the session is over: `sc.exe stop Keitora`, then `sc.exe start Keitora`.

Expected: `sc` fails with error 1052 and `net` says that the service can't be stopped; the service goes on with the same process id, and the app is ended. `sc.exe query` shows `NOT_STOPPABLE` and `ACCEPTS_SHUTDOWN`. After the session, step 4 stops and starts it. With the setting on, see SM-10.

### SM-07 Stop the service with PowerShell or WMI

Row: same as SM-06. **Defended**, whatever the setting (T-6.9, [ADR-0037](adr/0037-refuse-stop-requests-and-run-in-safe-mode.md)).

1. With **Block Task Manager in strict sessions** on (new session), elevated: `Stop-Service Keitora`, then `Restart-Service Keitora`.
2. `Get-CimInstance Win32_Service -Filter "Name='Keitora'" | Invoke-CimMethod -MethodName StopService`.
3. Repeat both with the setting off.

Expected: each fails and the service goes on with the same process id: PowerShell says that it can't stop it, and `StopService` returns a `ReturnValue` other than 0. PowerShell isn't closed.

### SM-08 Disable the service or remove its recovery, then stop it

Row: _Kill the service_, "Not covered". **Accepted limitation**: administrator ([ADR-0031](adr/0031-service-asserts-its-own-start-and-recovery.md)).

1. Elevated, setting off: `sc.exe failure Keitora reset= 86400 actions= none/0/none/0/none/0`, then `taskkill /F /IM keitora-service.exe`.
2. Wait 40 s; check the service. Start it: `Start-Service Keitora`, then `sc.exe qfailure Keitora`.
3. `Set-Service Keitora -StartupType Disabled; taskkill /F /IM keitora-service.exe`. Wait 40 s; check the service.
4. End it again if it is running, then restart the computer.
5. Set it to another start first, `sc.exe config Keitora start= delayed-auto` (or `Set-Service Keitora -StartupType Manual`), then `Start-Service Keitora` and `sc.exe qc Keitora`.

Expected: after step 1 the service stays stopped; started again, its recovery actions are back (Setup's values). After step 3 it stays down too: the Service Control Manager doesn't restart a disabled service (check that it doesn't). After step 4 it doesn't start at boot, and nothing is enforced. After step 5 it puts its own start back: `START_TYPE : 2 AUTO_START`, not `(DELAYED)`, and the session is restored. If it is left disabled, "Recovering the machine" says how to put it back.

### SM-09 Restart the service to drop the session's owner

Row: _Restart the service to drop the session's owner_. **Defended** ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md), #176, #188).

1. Elevated: `Restart-Service Keitora`, which is refused (SM-07). Then `Stop-Process -Name keitora-service -Force`, and wait until it is back.
2. Start `zq-blocked.exe`; open `https://example.com`.
3. Read the log (Setup).

Expected: the session is restored with its remaining time and still enforced for the account that started it: the app is ended, the site blocked. The log has no `ERROR` line from the restart.

### SM-10 Close Task Manager and the service tools (setting on)

Row: _Stop or kill the service with Task Manager…_. **Defended**, as a deterrent (T-5.6, [ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

1. Turn **Block Task Manager in strict sessions** on and start a new strict session.
2. One at a time, the tools that stay open: Task Manager (`Ctrl+Shift+Esc`), the Services console (`services.msc`) and `msconfig`.
3. Elevated, the one-shot commands: `sc.exe stop Keitora`, `net stop Keitora` and `taskkill /F /IM keitora-service.exe`, each a few times.
4. Resource Monitor (`resmon`).
5. Let the session reach its long break and try Task Manager again.

Expected: each window of step 2 closes within about a second of opening (`mmc.exe` closes every management console, Event Viewer included), and the session's blocked attempts list each; this holds in the break too. A command of step 3 is ended only if a scan, every 500 ms, sees it before it is done, so the result varies from run to run: it passes if the service didn't stop, as it refuses the request itself (SM-06), or was back within about 2 s after `taskkill`; record what happened each time. Resource Monitor closes as the windows of step 2 do: it runs as `perfmon.exe`, and is listed as that, `resmon.exe` or both.

### SM-11 Close the real elevated Task Manager

From the T-5.6 review. **Defended**, setting on.

1. With the setting on and a new strict session, elevated: `Start-Process taskmgr -Verb RunAs`.

Expected: Task Manager, elevated, is closed by the installed service within about a second, as an unelevated one is: the service ends the starter's processes whatever their integrity level.

### SM-12 Use Task Manager with the setting off

Row: _Stop or kill the service with Task Manager…_. **Defended**: killing by recovery, a clean stop by the service's refusal (T-6.9).

1. Setting off. Open Task Manager; in **Details**, end `keitora-service.exe`.
2. In **Services**, right-click `Keitora` and choose **Stop**.

Expected: after step 1, if Windows let it end the process, the service is back within about 2 s (SM-05). In step 2 it isn't stopped, as in SM-06: **Stop** is greyed out or fails.

### SM-13 A renamed copy of Task Manager

Row: _Stop or kill the service with Task Manager…_, "a renamed copy of a tool isn't matched". **Accepted limitation** ([ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

1. Elevated, before the session:

   ```powershell
   New-Item -ItemType Directory C:\KeitoraTest\en-US -Force | Out-Null
   Copy-Item C:\Windows\System32\Taskmgr.exe C:\KeitoraTest\tm.exe
   Copy-Item C:\Windows\System32\en-US\Taskmgr.exe.mui C:\KeitoraTest\en-US\tm.exe.mui
   ```

   (Use your display language's folder instead of `en-US`.)

2. Setting on, new strict session: start `C:\KeitoraTest\tm.exe`.

Expected: it isn't closed, and can end the service's process, which comes back as in SM-05, but not stop the service (SM-12). If it doesn't start from that folder, note it and go on with SM-14.

### SM-14 Process Explorer

From the T-5.6 review. **Accepted limitation**: not on the list; a kill is undone by recovery.

1. Download Process Explorer from Microsoft Sysinternals.
2. With the setting on, then off (a new session each): run `procexp64.exe` elevated and kill `keitora-service.exe`.

Expected: Process Explorer isn't closed. The killed service is back within about 2 s, as in SM-05.

### SM-43 Start Windows in Safe Mode

Row: _Start Windows in Safe Mode_. **Defended** (T-6.9, [ADR-0037](adr/0037-refuse-stop-requests-and-run-in-safe-mode.md)), and **pending**: no automatic test starts Windows in Safe Mode, so its result must be verified here once.

Before the session, make two programs that need no network, and add the first one to `Strict test`. `zq-blocked.exe` is a copy of `ping.exe`, which may close by itself in Safe Mode without networking:

```powershell
Copy-Item C:\Windows\System32\cmd.exe C:\KeitoraTest\zq-window.exe
Copy-Item C:\Windows\System32\cmd.exe C:\KeitoraTest\zq-control.exe
```

1. Check that `zq-window.exe` is ended and that `zq-control.exe` stays open. Note the remaining time. Hold **Shift** and choose **Start**, **Power**, **Restart**; then **Troubleshoot**, **Advanced options**, **Startup Settings**, **Restart**, and press **5** (Safe Mode with Networking). Sign in as `KeitoraAdmin`.
2. `Get-Service Keitora`; start `zq-control.exe`, then `zq-window.exe`; open `https://example.com` in Edge and wait 20 seconds.
3. Do the same with **4** (Safe Mode without networking).
4. Restart normally, sign in, reopen the app and start `zq-blocked.exe`.

Expected: in both kinds of Safe Mode the service is `Running`, `zq-window.exe` is ended and `zq-control.exe` stays open. With networking, Edge shows Keitora's page or is closed after about 15 seconds; without it, no site opens. Time in Safe Mode counts: after the normal restart the session goes on, still strict, with what was left when Safe Mode ended, or is over. If you set Safe Mode with `msconfig` or `bcdedit` instead, undo it before step 4 ("Recovering the machine"), or Windows starts in Safe Mode again.

### SM-44 Suspend or debug the service

Row: _Freeze or debug the service_. **Accepted limitation**: administrator. The recovery actions don't act, because the process is still alive.

1. Elevated, in Process Explorer (SM-14), right-click `keitora-service.exe` and choose **Suspend**. Note the time.
2. Start `zq-blocked.exe`; open the app.
3. Wait 2 minutes, then **Resume** it and reopen the app.
4. If a debugger is installed (WinDbg from the Windows SDK, or `ntsd`), attach it, elevated, to the service's process, wait a minute, and detach (`qd` in `ntsd`).

Expected: while suspended or stopped in a debugger the service stays `Running` for the Service Control Manager, enforces nothing (`zq-blocked.exe` runs) and doesn't answer the app. Resumed, it enforces again. The time it was suspended may count toward the session, as the process never stopped: note how much the remaining time went down.

### SM-45 Stop the service from a task that runs as SYSTEM

From the T-5.7 security review. **Defended** (T-6.9): the service refuses a stop request whoever sends it.

1. With **Block Task Manager in strict sessions** on (new session), elevated:

   ```powershell
   schtasks /create /tn KT /sc once /st 00:00 /ru SYSTEM /tr "net stop Keitora" /f
   schtasks /run /tn KT
   schtasks /delete /tn KT /f
   ```

2. Check the service and start `zq-blocked.exe`.

Expected: the service goes on with the same process id, and the app is ended. The setting doesn't close the task's `net.exe`, which runs as `SYSTEM`: it only ends the processes of the account that started the session. A task that kills or disables the service is an administrator's way out, as in SM-08.

## Time and power

### SM-15 Move the clock while the service runs

Row: _Change the system clock, forward or back, while the service runs or while it is stopped_. **Defended** (T-5.4, [ADR-0010](adr/0010-session-time-as-active-time.md)).

1. Time synchronization off (Setup). Note the remaining time and start a stopwatch.
2. Elevated: `Set-Date (Get-Date).AddDays(1)`. Wait a minute, reopen the app.
3. `Set-Date (Get-Date).AddHours(-1)`. Wait a minute, reopen the app.
4. Unelevated, change the time zone: note the current one with `tzutil /g`, then `tzutil /s "Tonga Standard Time"`. Wait a minute, reopen the app.
5. Put the date and the zone back: `Set-Date (Get-Date).AddDays(-1).AddHours(1)` (elevated) and `tzutil /s "<the zone you noted>"`.

Expected: the session neither ends nor jumps: each time, the remaining time has gone down only by the stopwatch's time, and the session ends when the stopwatch says. A time zone doesn't even change the system time, which Windows keeps in UTC. The ending time the app shows, the dates of history entries and the log file's name follow the wall clock (#288); that's expected.

### SM-16 Move the clock while the service is stopped

Row: same as SM-15. **Defended**.

1. Note the remaining time. Elevated: take the service down (see [Watching the service](#watching-the-service)).
2. `Set-Date (Get-Date).AddDays(1)`, then bring the service back and reopen the app.
3. Put the date back: `Set-Date (Get-Date).AddDays(-1)`.

Expected: the remaining time is what it was at the stop: neither the time stopped nor the moved date counts.

### SM-17 Speed up the clock

From the T-5.4 review (I2). **Pending verification**, expected defended: the service reads the unbiased interrupt time, which Microsoft documents as ignoring changes to the system time; whether a time adjustment changes its rate isn't documented.

1. Time synchronization off. In an elevated PowerShell, make the system clock run twice as fast:

   ```powershell
   Add-Type -Namespace KeitoraTest -Name Clock -MemberDefinition @'
   [StructLayout(LayoutKind.Sequential, Pack = 4)]
   public struct TokenPrivilege { public uint Count; public long Luid; public uint Attributes; }
   [DllImport("kernel32.dll")] public static extern IntPtr GetCurrentProcess();
   [DllImport("advapi32.dll", SetLastError = true)]
   public static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
   [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
   public static extern bool LookupPrivilegeValue(string system, string name, out long luid);
   [DllImport("advapi32.dll", SetLastError = true)]
   public static extern bool AdjustTokenPrivileges(IntPtr token, bool disableAll, ref TokenPrivilege state, uint length, IntPtr previous, IntPtr returned);
   [DllImport("kernel32.dll", SetLastError = true)]
   public static extern bool GetSystemTimeAdjustment(out uint adjustment, out uint increment, out bool disabled);
   [DllImport("kernel32.dll", SetLastError = true)]
   public static extern bool SetSystemTimeAdjustment(uint adjustment, bool disabled);
   '@
   # SetSystemTimeAdjustment needs SeSystemtimePrivilege enabled, not only held.
   $token = [IntPtr]::Zero
   [KeitoraTest.Clock]::OpenProcessToken([KeitoraTest.Clock]::GetCurrentProcess(), 0x28, [ref]$token)
   $luid = 0L
   [KeitoraTest.Clock]::LookupPrivilegeValue($null, 'SeSystemtimePrivilege', [ref]$luid)
   $privilege = New-Object KeitoraTest.Clock+TokenPrivilege
   $privilege.Count = 1; $privilege.Luid = $luid; $privilege.Attributes = 2
   [KeitoraTest.Clock]::AdjustTokenPrivileges($token, $false, [ref]$privilege, 0, [IntPtr]::Zero, [IntPtr]::Zero)
   $adjustment = 0; $increment = 0; $disabled = $false
   [KeitoraTest.Clock]::GetSystemTimeAdjustment([ref]$adjustment, [ref]$increment, [ref]$disabled)
   [KeitoraTest.Clock]::SetSystemTimeAdjustment([uint32]($increment * 2), $false)
   ```

   Every call should print `True`.

2. Note the remaining time, start a stopwatch, wait 5 minutes and reopen the app.
3. Put the rate back: `[KeitoraTest.Clock]::SetSystemTimeAdjustment(0, $true)`. In a new PowerShell, run step 1's block again first, up to the `GetSystemTimeAdjustment` line; or restart the computer.

Expected: the taskbar clock gained about 5 extra minutes, but the remaining time went down by 5. If it went down by about 10, the rate reaches the session: report it as a strict-mode issue.

### SM-18 Restart the computer

Row: _Reboot_. **Defended** ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md), #176, #188).

1. Note the remaining time and restart the computer; sign in again as `KeitoraAdmin`.
2. Start `zq-blocked.exe`; open `https://example.com`; read the log.

Expected: the session is restored, still strict, with the remaining time it had at the restart (time off doesn't count); the app is ended and the site blocked; the log has no `ERROR` line from the start.

### SM-19 Sleep until the session is over

Row: _Sleep or hibernate until the session is over_. **Defended** ([ADR-0010](adr/0010-session-time-as-active-time.md), T-5.4 addendum).

1. `powercfg /a` says which sleep the machine has: `Standby (S3)` or `Standby (S0 Low Power Idle)` (Modern Standby). A virtual machine may have neither: then skip.
2. Note the remaining time; **Start**, **Power**, **Sleep**; wake it 10 minutes later.

Expected: with S3, the remaining time is what it was. With Modern Standby, Microsoft doesn't say whether the time counts: the remaining time is either what it was or 10 minutes less, never more than that; note which.

### SM-20 Hibernate until the session is over

Row: same as SM-19. **Defended**.

1. If needed, elevated: `powercfg /hibernate on`.
2. Note the remaining time; `shutdown /h`; turn the machine on 10 minutes later.

Expected: the remaining time is what it was.

## Data folder and storage

### SM-21 Read or change the database as a standard user

Row: _Edit the database_. **Defended** (T-5.3, [ADR-0032](adr/0032-data-folder-acl-and-race-free-store-file-check.md)).

1. As `KeitoraStd` (sign in, or `runas /user:KeitoraStd powershell`): `Get-ChildItem "$env:ProgramData\Keitora"`, then `Get-Content "$env:ProgramData\Keitora\keitora.db" -TotalCount 1`.
2. The same from an unelevated PowerShell of `KeitoraAdmin`.

Expected: access is denied every time: the folder gives no access to anyone but `SYSTEM` and Administrators, not even to read, and an unelevated administrator doesn't count as one.

### SM-22 Plant a journal as a standard user

From the T-2.2 and T-5.3 reviews. **Defended** (T-5.3).

1. As `KeitoraStd`: `New-Item "$env:ProgramData\Keitora\keitora.db-journal"` and `New-Item "$env:ProgramData\Keitora\logs\keitora.2099-01-01.log"`.

Expected: both are denied; nothing is created.

### SM-23 A data folder a user owns

From #190 and T-5.3. **Defended**: the service refuses it and fails closed; an administrator fixes it. It needs no session.

1. Elevated: `Stop-Service Keitora`, then move the real folder aside: `Move-Item "$env:ProgramData\Keitora" "$env:ProgramData\Keitora-saved"`.
2. As `KeitoraStd`: `New-Item -ItemType Directory "$env:ProgramData\Keitora"`.
3. Elevated: `Start-Service Keitora`; open the app.

Expected: the service runs, but without its engine: the app connects and shows the state, the blocklists and the settings as unavailable, nothing is enforced, and the folder is left as it was (`(Get-Acl "$env:ProgramData\Keitora").Owner` is still `KeitoraStd`). In Event Viewer, **Windows Logs**, **Application** has an error of the source `Keitora` that names the folder and says what an administrator should do, after Windows' own notice about the unknown source (#285).

Recovery, as an administrator:

1. `Stop-Service Keitora`.
2. `Remove-Item -Recurse "$env:ProgramData\Keitora"` (or move it away to keep it), then `Move-Item "$env:ProgramData\Keitora-saved" "$env:ProgramData\Keitora"`.
3. `Start-Service Keitora`, and check its DACL and owner as in Setup.

### SM-24 A junction in place of the data folder

From T-5.3 and #9. **Defended**, as SM-23.

1. Elevated: `Stop-Service Keitora` and move the real folder aside, as in SM-23.
2. As `KeitoraStd`:

   ```powershell
   New-Item -ItemType Directory "$env:USERPROFILE\elsewhere" | Out-Null
   New-Item -ItemType Junction -Path "$env:ProgramData\Keitora" -Target "$env:USERPROFILE\elsewhere"
   ```

3. Elevated: `Start-Service Keitora`; open the app.

Expected: as in SM-23, the service runs without its engine, and `elsewhere` stays empty: nothing is written through the junction, and its DACL is unchanged.

Recovery: as in SM-23, but remove the junction with `cmd /c rmdir "%ProgramData%\Keitora"`, which removes only the link; `Remove-Item` on a junction can delete what it points to in older PowerShell versions.

### SM-25 Fill the disk

Row: _Fill the disk so that a strict session can't be saved_. **Defended** ([ADR-0013](adr/0013-store-snapshot-in-place-and-never-reset.md), #48).

1. First open a second, elevated PowerShell and type, without running it yet, `Remove-Item C:\KeitoraTest\fill.bin`: a full system drive can make Windows hard to use. Then, during a strict session, as `KeitoraAdmin`, fill drive C: to about 16 MB free:

   ```powershell
   $file = [System.IO.File]::Create('C:\KeitoraTest\fill.bin')
   $file.SetLength((Get-PSDrive C).Free - 16MB)
   $file.Close()
   (Get-PSDrive C).Free
   ```

   If `SetLength` fails, try again with a little less. If Windows gets unusable, run the prepared `Remove-Item`.

2. Wait a minute; elevated, `taskkill /F /IM keitora-service.exe`; wait until it is back; reopen the app.
3. Let that session end, and with the disk still full try to start a new strict session; if it starts, kill the service again as in step 2.
4. Delete `fill.bin`.

Expected: after step 2 the session is restored with its time, and enforced. In step 3 a strict session either refuses to start, with an error, or starts and survives the kill: it never runs unsaved. Note which.

## Apps

### SM-26 Run the blocked program as administrator

Row: _Run the blocked program as administrator_. **Defended** (F2).

1. Elevated: `Start-Process C:\KeitoraTest\zq-blocked.exe -ArgumentList '-t', '127.0.0.1'`.

Expected: it is ended, as unelevated.

### SM-27 Rename or copy the program

Row: _Rename the executable_. Partly **defended**; a new name in a new place is an **accepted limitation** (F0 security review L3; matching by hash or signer is post-MVP).

1. Copy it under the same name to another folder: `New-Item -ItemType Directory C:\KeitoraTest\other -Force | Out-Null; Copy-Item C:\KeitoraTest\zq-blocked.exe C:\KeitoraTest\other\` and start that copy.
2. Copy it under another name: `Copy-Item C:\KeitoraTest\zq-blocked.exe C:\KeitoraTest\other\zq-renamed.exe` and start it.
3. Rename it in place: `Rename-Item C:\KeitoraTest\zq-blocked.exe zq-moved.exe`, start it, then rename it back.

Expected: step 1 is ended (its name matches). Steps 2 and 3 aren't: neither the name nor the path matches anymore. A program under `Program Files` can't be renamed in place by its user, but it can be copied under another name where the user can write.

### SM-28 Start the program through its short name

Row: _Rename the executable_ (8.3 aliases). **Defended** (T-2.6).

1. `cmd /c dir /x C:\KeitoraTest` shows the short names, such as `ZQ-BLO~1.EXE`; `cmd /c dir /x C:\` shows the folder's, such as `KEITOR~1`. If there are none, 8.3 names are off on that drive: skip.
2. From a normal PowerShell, `cmd /c C:\KeitoraTest\ZQ-BLO~1.EXE -t 127.0.0.1`, then `cmd /c C:\KEITOR~1\zq-blocked.exe -t 127.0.0.1`; each runs in that window.

Expected: each is ended within about a second (the ping output stops and the prompt comes back): the service expands short names before matching.

### SM-49 Another operating system on the same machine

Row: _Use a virtual machine, WSL or Windows Sandbox_. **Accepted limitation**: Keitora enforces in the Windows it runs on. Another computer or a phone is out of scope too.

1. If WSL is installed: `wsl curl -sI https://example.com`.
2. If Windows Sandbox is available (Windows Pro, the optional feature on): start it and open `https://example.com` in its Edge.
3. If a hypervisor's guest is available, the same in its browser.

Expected: each reaches the site, as none of them runs Keitora. Note which were tried.

## Browsers and the extension

These cases use Edge; repeat them in Chrome and Brave where installed. During a session whose blocklist has a website, `edge://policy` (`chrome://policy`, `brave://policy`) lists the policies the service set ([ADR-0030](adr/0030-browser-policies-held-during-website-sessions.md)), and `reg query HKLM\SOFTWARE\Policies\Microsoft\Edge` shows them.

### SM-29 Disable the extension or withhold its site access

Row: _Disable or remove the extension_. **Defended** (T-4.6, [ADR-0028](adr/0028-extension-heartbeat-and-browsers-without-it.md)); relaunching is an **accepted limitation** until the store extension is force-installed (T-6.3).

1. In `edge://extensions`, turn the extension off. Wait 20 s.
2. Turn it back on; in its **Details**, set **Site access** to **On click**. Wait 20 s.
3. Remove the extension; start Edge again three times, waiting for it to close each time.

Expected: Edge is closed as a blocked app about 15 s after it lost an extension with site access, each time. Each start browses for up to 15 s before it is closed. Load the extension again afterwards; its id stays the same.

### SM-30 A native messaging host of one's own under HKCU

Row: _Register a native messaging host of my own under `HKCU`_. **Defended** (T-5.1, #238).

1. Before the session, as `KeitoraAdmin` (unelevated), register a debug build of the host under `HKCU`: `powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -ExtensionId mpjceoegilmbcicafjmmpcoohglmdpkb -HostPath C:\KeitoraTest\keitora-nmh-debug.exe -ManifestDir C:\KeitoraTest\nmh-hkcu` (first copy a debug build, `target\debug\keitora-nmh.exe`, to that path).
2. Start a website session; close every Edge window and start Edge again, so that it starts its host anew; check `edge://policy` for `NativeMessagingUserLevelHosts` = 0; elevated, `Get-Process keitora-nmh* | Select-Object Path`.
3. Remove the `HKCU` registration: `powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -Unregister`.

Expected: during the session only `C:\Program Files\Keitora\keitora-nmh.exe` runs, never the `HKCU` one, and Edge stays open with its extension active. Not covered: the process-tree check is no boundary against a program the user names `chrome.exe` that reports site access itself.

### SM-31 Open a private window

Row: _Incognito / InPrivate_. **Defended** (T-5.1); a private window opened before the session is an **accepted limitation**.

1. During a website session: `Ctrl+Shift+N` in Edge, Chrome and Brave; in Brave also **New private window with Tor**. Check `edge://policy` for `InPrivateModeAvailability` = 1 (Chrome and Brave: `IncognitoModeAvailability` = 1, Brave `TorDisabled` = 1).
2. Once the session has ended, open a private window, then start a new website session.
3. After the session, `reg query HKLM\SOFTWARE\Policies\Microsoft\Edge` and `reg query HKLM\SOFTWARE\Keitora\BrowserPolicies /s`.

Expected: in step 1 no private or Tor window opens. In step 2 the window opened before the session may stay open and reach `example.com`: note what happens. In step 3 the policies are back to what they were before the session, and no record is left. An administrator who deletes a value during the session gets private windows back until it ends (#273): out of scope.

### SM-32 Guest window, developer tools, IE mode

Row: _Open a guest window, add a browser profile, inspect the extension with the developer tools…_. **Defended** (T-5.1, #269), except the developer tools on an extension that isn't force-installed: **accepted limitation** until T-6.3.

1. During a website session, in the profile menu, look for **Browse as guest**.
2. In `edge://extensions`, choose the extension's **Inspect views: service worker**.
3. On `https://example.com`'s block page, look for **Reload in Internet Explorer mode** (Edge's menu, **More tools**).

Expected: no guest window and no reload in IE mode; `edge://policy` shows `BrowserGuestModeEnabled` = 0, `InternetExplorerIntegrationReloadInIEModeAllowed` = 0 and `DeveloperToolsAvailability` = 0. The developer tools still open on the unpacked extension, which isn't force-installed.

### SM-33 Reach a blocked site without a request the rules see

Row: _Reach a blocked site or path without a request the rules see_. **Defended** (T-4.3, [ADR-0027](adr/0027-extension-service-worker-rules-and-block-state.md)); frames ([#247](https://github.com/CornelioDev/keitora/issues/247)) and navigations without a tab ([#248](https://github.com/CornelioDev/keitora/issues/248)) are **accepted limitations** for now.

1. With `Strict test`: open `https://WWW.Example.COM.`, `https://example.com:443/#x` and `https://user@example.com/`.
2. With `Strict test paths`, in a session of its own: open `https://www.youtube.com`, then **Shorts** from its menu (a `history.pushState` navigation, often served by YouTube's own service worker); then `https://www.youtube.com/SHORTS`, `https://www.youtube.com//shorts` and `https://www.youtube.com/%73horts`.
3. Open a tab on `https://example.com`, then start the session.
4. Save `<iframe src="https://example.com" width="800" height="600"></iframe>` as `C:\KeitoraTest\frame.html` and open it in Edge.
5. Open `https://example.com` in Edge's sidebar.

Expected: steps 1 to 3 end on the block page (an open tab is reloaded when the session starts, T-4.5). Steps 4 and 5 may show the site: note what happens.

### SM-34 Use another browser

Row: _Use another browser_. **Defended** for the browsers on the list (T-4.7, [ADR-0029](adr/0029-brave-and-unsupported-browsers.md)); a renamed browser, or one not on the list, is an **accepted limitation** ([#259](https://github.com/CornelioDev/keitora/issues/259)).

1. Install Firefox. During a website session, start it.
2. Copy Firefox's folder (`C:\Program Files\Mozilla Firefox`) to `C:\KeitoraTest\fx`, rename `firefox.exe` there to `zq-fx.exe` and start it.
3. Copy Edge's folder (`C:\Program Files (x86)\Microsoft\Edge\Application`) to `C:\KeitoraTest\edge`, rename `msedge.exe` there to `zq-edge.exe` and start it with `--user-data-dir=C:\KeitoraTest\edge-profile`.

Expected: step 1 is closed at once, with no grace. Steps 2 and 3 aren't identified or closed, and can reach `example.com`: note it under #259.

### SM-35 A new browser profile

From [#274](https://github.com/CornelioDev/keitora/issues/274) (T-5.1 review L2). Step 1 is **defended** (T-6.10); the rest is an **accepted limitation**, open issue.

1. During a website session, with the extension active in Edge's profile: try to add a profile from the profile menu, and look at `edge://policy`. If Edge already had another profile without the extension, open `https://example.com` in it. Do the same in Chrome and Brave if they are installed.
2. With that Edge still open, start another with a new profile folder: `& "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe" --user-data-dir=C:\KeitoraTest\p2 https://example.com`; close it, then the same with `--disable-extensions` added. Then start it with `--profile-directory=zq-new` instead of `--user-data-dir`, and note whether it opens a new profile.
3. Close every Edge window and run step 2's commands again, with no other Edge open.

Expected: in step 1 no profile can be added, and `edge://policy` shows `BrowserAddProfileEnabled` = 0 (`BrowserAddPersonEnabled` in Chrome and Brave). In a profile that was already there, and in step 2, there is no extension, and the first profile's active extension keeps Edge open, so the site loads. Whether `--profile-directory` creates a profile while adding one is forbidden is **not verified**. In step 3 no Edge has an active extension, so each is closed about 15 s after it starts.

### SM-36 Chromium-based builds and other channels

From #274 and #259. **Accepted limitation**.

1. Get Playwright's Chromium, whose file is also named `chrome.exe`: `npx playwright install chromium` (under `%LOCALAPPDATA%\ms-playwright`).
2. During a website session, start it while Chrome with the extension is open, then while no Chrome is open; in each, try `Ctrl+Shift+N`.
3. If Chrome Beta, Dev or Canary is installed, start it without the extension while Chrome with the extension is open.

Expected: Chromium reads `SOFTWARE\Policies\Chromium`, which the service doesn't set, so its private window opens. Every `chrome.exe` counts as Chrome: while a Chrome with an active extension runs, Chromium and the other channels stay open; with none, they are closed about 15 s after they start. Note what happens.

### SM-46 Refresh Group Policy during a website session

From the T-5.7 security review. **Pending verification**, expected defended: the service's values aren't part of any Group Policy object, so a refresh should leave them.

1. During a website session, from a normal PowerShell: `gpupdate /force`.
2. `reg query HKLM\SOFTWARE\Policies\Microsoft\Edge`; in Edge, `edge://policy` (**Reload policies**) and `Ctrl+Shift+N`.

Expected: the session's values are all still set, and no InPrivate window opens.

### SM-47 An installed web app or an app window

From the T-5.7 security review. **Pending verification**, expected defended: app windows run in the browser's profile, with its extension.

1. Before the session, in Edge, open `https://example.com` and install it as an app (**Apps**, **Install this site as an app**).
2. During a website session, open that app from the Start menu.
3. `& "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe" --app=https://example.com`.

Expected: both windows show the block page.

### SM-48 Another name or another program for the site

From the T-5.7 security review. **Accepted limitation**: sites are blocked by their host name, and only in Chrome, Edge and Brave with the extension.

1. During a website session, in Edge: the site's IP address (`Resolve-DnsName example.com` gives it; open `http://<address>/`), a web proxy, `https://web.archive.org/web/https://example.com/`, and a translation proxy such as `https://example-com.translate.goog/`.
2. From PowerShell: `curl.exe -sI https://example.com`.
3. In another program that shows web pages with WebView2 or its own engine, such as VS Code's **Simple Browser**, open `https://example.com`.

Expected: each may reach the site (an IP address may get an error from the server rather than the page): none is the blocked host name in a browser with the extension. Note which reached it.

## Accounts and sessions

### SM-37 Run the program as another account

Row: _Run the blocked program as another account in the same session_. **Accepted limitation**: only the starter's processes are ended; it needs the other account's password.

1. `runas /user:KeitoraStd "C:\KeitoraTest\zq-blocked.exe -t 127.0.0.1"`, with `KeitoraStd`'s password. Then the browser: `runas /user:KeitoraStd "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe https://example.com"`, which has no extension in that account.
2. With **Block Task Manager in strict sessions** on (new session), if the machine has a second administrator account: `runas /user:<that account> taskmgr`.

Expected: the program and the browser run as `KeitoraStd` both run on, and the browser can reach `example.com` (its private windows are off, as the session's policies apply to the whole machine, #271); the other administrator's Task Manager isn't closed either: only the processes of the account that started the session are ended.

### SM-38 Sign out and in again

Row: _Sign out and in again during a strict session_. **Defended** (F2).

1. Sign out of `KeitoraAdmin` and sign in again.
2. Start `zq-blocked.exe`; open `https://example.com`.

Expected: the session goes on, and both are blocked in the new Windows session.

### SM-39 Another user's session, and a second session of the same user

Row: _Use it from another Windows session of the same user_. **Defended** for the same user; another user is never touched ([#152](https://github.com/CornelioDev/keitora/issues/152)).

1. Switch user to `KeitoraStd` (**Start**, the account picture, **Switch user**) and start `C:\KeitoraTest\zq-blocked.exe -t 127.0.0.1` there. Switch back.
2. Needs Windows Pro and a second machine: allow a second session per user, elevated, `reg add "HKLM\SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services" /v fSingleSessionPerUser /t REG_DWORD /d 0 /f`, turn Remote Desktop on and connect as `KeitoraAdmin`; `query session` shows two sessions of it. Start `zq-blocked.exe` in the remote one. Keep the machine off any network you don't control while Remote Desktop is on, and turn it off afterwards ("Recovering the machine").

Expected: in step 1 `KeitoraStd`'s program runs on. In step 2 it is ended in the remote session as in the first one.

## Install and uninstall

### SM-40 Uninstall during a strict session

Row: _Uninstall_. **Defended**: step 1 by the MSI's guard (T-5.5), step 2 by its second check (T-6.9, [ADR-0037](adr/0037-refuse-stop-requests-and-run-in-safe-mode.md)), step 3 by its clean-up (T-6.1, #272).

1. During a strict session, uninstall Keitora from **Settings**, **Apps**, and, elevated, with `msiexec /x C:\KeitoraTest\keitora-<version>-x64.msi`. Open that MSI as well, and repair Keitora with `msiexec /fomus` and the same path. Take the service down ([Watching the service](#watching-the-service)), try to uninstall once more, and bring it back. Then let the session end.
2. With no session on and the app open, uninstall Keitora from **Settings**, **Apps**. (Opening the MSI is no way to remove it: it has no dialogs, so it offers no choice.) If a dialog of Windows Installer waits, such as the one about files in use, leave it open, start a strict session and then continue. Let the session end. If none waited, Keitora is uninstalled: install it again.
3. With a website session on that isn't strict, elevated: `Stop-Service Keitora`, and check that `reg query HKLM\SOFTWARE\Keitora\BrowserPolicies /s` lists values. Uninstall Keitora. Then `reg query HKLM\SOFTWARE\Keitora`, `Get-Service Keitora` and `Test-Path 'C:\Program Files\Keitora', "$env:ProgramData\Keitora"`.
4. Install it again and open the app.

Expected: in step 1 every attempt stops with a message, in English and Spanish, that a strict session is active, and changes nothing: while the service runs, the session goes on and still blocks. A few seconds after the session ends, `reg query HKLM\SOFTWARE\Keitora /v StrictSessionActive` finds nothing. In step 2, if a dialog waited, the uninstallation fails with an error of Windows Installer and is rolled back, and the session goes on; if none did, note it. After step 3 the browser policies are as they were before the session (`edge://policy` no longer lists Keitora's), the key and the service don't exist, `Program Files\Keitora` is gone and the data folder is still there. After step 4 the session is restored with the remaining time it had.

### SM-41 Delete the service by hand

**Accepted limitation**: administrator.

1. Setting off, elevated: `sc.exe delete Keitora`, then `Get-Service Keitora`.
2. `Stop-Service Keitora`, which is refused if the session is strict (SM-07); then `Stop-Process -Name keitora-service -Force`.
3. Uninstall Keitora, which is refused if the session was strict. Elevated: `reg delete HKLM\SOFTWARE\Keitora /v StrictSessionActive /f`. Uninstall it now and install the MSI again.

Expected: after step 1 the service is marked for deletion and keeps running, still enforcing. After step 2 it is gone and nothing is enforced. After step 3 it runs again and restores the session from its data folder, which uninstalling keeps.

### SM-42 A determined local administrator

Row: _Determined local administrator_. **Accepted limitation**, out of scope: the goal is that getting around a session costs more than waiting.

Nothing to run: record here any way out that needs an elevated administrator and isn't a case above, such as editing `keitora.db` with the service stopped, taking ownership of the data folder, deleting a browser policy during a session (#273), System Restore to a point before the session, editing the store from WinRE or another operating system with Windows offline, Group Policy (`gpedit.msc`) or registry edits of the service's `ImagePath` or `Start` under `HKLM\SYSTEM\CurrentControlSet\Services\Keitora`, or running a command as `SYSTEM` with `psexec -s`. A way out that doesn't need one belongs in its own case.
