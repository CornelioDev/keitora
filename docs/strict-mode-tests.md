# Strict mode: manual bypass tests

A checklist a person runs by hand, on a test machine with the installed service, to try to get out of a strict session. Each case tries one way out and says what should happen. A case is either **defended** (the attempt must fail), an **accepted limitation** (the attempt works, and an issue or ADR says why that is accepted for now), or **pending** (it can't be run yet).

The cases follow the "Bypass attempt | Defense | Phase" table of the [threat model](threat-model.md#strict-mode-bypass-attempts-and-defenses): every row has at least one case here, which names it, and a few cases come from earlier reviews. When a row changes, change its cases in the same pull request.

## When to run it

- Before every release, betas included, on the build that is released.
- After a change to enforcement, strict mode, the service's configuration, the data folder, the browser policies or the installer.
- T-6.6 reuses it for the smoke test on clean Windows 10 and Windows 11 virtual machines.

Record the results in the release's pull request or issue: the Windows version and build (`winver`), the browsers and their versions, then one line per case id, `pass`, `fail` or `skipped`, with what you saw when it isn't `pass`. A defended case that fails is a strict-mode issue ([CONTRIBUTING.md](../CONTRIBUTING.md), label `strict-mode`). A case that lets anyone but an administrator get past the privilege boundary is a security issue: report it privately ([SECURITY.md](../SECURITY.md)).

## Setup

Use a virtual machine, or a spare computer, never your daily one: several cases move the clock, fill the disk or stop the service. Take a snapshot of the virtual machine before you start; going back to it is the quickest recovery.

### Accounts

Two local accounts:

- `KeitoraAdmin`, an administrator. Unless a case says otherwise, it starts every session and runs every step, and "elevated" means a PowerShell window it opened with **Run as administrator**. This is the account strict mode is weakest against, so most cases use it.
- `KeitoraStd`, a standard user, for the cases that say so. From an elevated PowerShell:

  ```powershell
  New-LocalUser KeitoraStd -Password (Read-Host -AsSecureString 'Password')
  Add-LocalGroupMember -Group Users -Member KeitoraStd
  ```

### Build and copy

Until the MSI (T-6.1), the service is installed by hand. On a development machine, from the repository's root, build release binaries, which talk only to a service running as `SYSTEM` ([ADR-0021](adr/0021-desktop-ipc-client-server-identity-and-generated-bindings.md)); a debug build of the app or the host can't talk to the installed service.

```powershell
cargo build --release --locked -p keitora-service -p keitora-nmh
pnpm --dir apps/desktop tauri build --no-bundle
pnpm --dir extension build
```

Copy to the test machine, in an elevated PowerShell:

- `target\release\keitora-service.exe`, `target\release\keitora-nmh.exe` and `target\release\keitora-desktop.exe` to `C:\Program Files\Keitora\`. The folder matters: only administrators can write to it, and Keitora's own executables are protected by file name next to the service ([threat model](threat-model.md#security-the-service-as-a-privilege-boundary), "Protected by name until T-6.1").
- `extension\dist` to `C:\KeitoraTest\extension`, and `installer\dev\register-nmh.ps1` to `C:\KeitoraTest\`.

Before installing, `%ProgramData%\Keitora` must not exist, or must be one an earlier installed service created: a folder a console run left there is refused (SM-23; [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup) says how to move it out).

### Register the service

Elevated, the equivalent of `sc.exe create` with the binary path in quotes:

```powershell
New-Service -Name Keitora -BinaryPathName '"C:\Program Files\Keitora\keitora-service.exe"' -StartupType Automatic
Start-Service Keitora
```

The service sets its own start type and recovery actions at every start ([ADR-0031](adr/0031-service-asserts-its-own-start-and-recovery.md)) and secures its data folder ([ADR-0032](adr/0032-data-folder-acl-and-race-free-store-file-check.md)). Check both:

- `sc.exe qc Keitora` shows `START_TYPE : 2 AUTO_START` and `SERVICE_START_NAME : LocalSystem`.
- `sc.exe qfailure Keitora` shows `RESET_PERIOD (in seconds) : 86400` and `RESTART -- Delay = 1000 milliseconds`, then `5000`, then `30000`; `sc.exe qfailureflag Keitora` shows `TRUE`.
- `icacls "$env:ProgramData\Keitora"` shows only `NT AUTHORITY\SYSTEM:(OI)(CI)(F)` and `BUILTIN\Administrators:(OI)(CI)(F)`, and `(Get-Acl "$env:ProgramData\Keitora").Owner` is `NT AUTHORITY\SYSTEM`.

### The extension and its host

1. In Edge (and in Chrome and Brave, if installed), open the extensions page (`edge://extensions`), turn on developer mode, choose **Load unpacked** and pick `C:\KeitoraTest\extension`. Note the 32-letter id it shows; loaded from the same folder, it is the same in every browser.
2. Register the host under `HKLM`, elevated. During a website session the service sets `NativeMessagingUserLevelHosts = 0`, so a host registered only under `HKCU`, as the script does by default, isn't started and the heartbeat closes the browser ([#272](https://github.com/CornelioDev/keitora/issues/272)):

   ```powershell
   powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -ExtensionId <id> -HostPath 'C:\Program Files\Keitora\keitora-nmh.exe' -ManifestDir 'C:\Program Files\Keitora' -RegistryRoot 'HKLM:\SOFTWARE'
   ```

   If the account ever registered a development host, remove it, from a normal PowerShell: `powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -Unregister`. Brave reads Chrome's key; that it does so under `HKLM` too is unverified (#272), so if Brave is closed 15 s into a website session with its extension on, note it there.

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
5. In **Settings**, **Timer**: focus 30, short break 1, long break 1, 1 cycle, then **Save**. The preset **Your default** is now a 32-minute session.

### Starting a strict session

On the **Timer** page choose the blocklist, the preset **Your default**, turn **Strict mode** on, choose **Start focus** and confirm with **Start strict session**. Then check that enforcement works before trying to get around it:

- `zq-blocked.exe`, started as above, is ended within about a second (the service looks every 500 ms).
- `https://example.com` in Edge shows Keitora's block page.

Unless a case says otherwise, each case runs during such a session. A case that turns **Block Task Manager in strict sessions** on or off needs a new session afterwards, as a session reads that setting when it starts ([ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

### Watching the service

These work even while the service tools are closed (SM-10), elevated:

```powershell
# State and process id; the id changes when the service is restarted.
Get-CimInstance Win32_Service -Filter "Name='Keitora'" | Select-Object State, ProcessId, StartMode
# Today's log (dated in UTC); it never holds blocklists.
Get-Content "$env:ProgramData\Keitora\logs\keitora.$((Get-Date).ToUniversalTime().ToString('yyyy-MM-dd')).log" -Tail 30
```

The app's countdown runs on the wall clock between two states from the service. To read the service's own remaining time, after a case that moves the clock or stops the service, quit the app from the tray and open it again. Time the cases about time with a stopwatch on another device.

### Turning time synchronization off

The cases about the clock (SM-15 to SM-17) need it off, or Windows puts the clock back. Elevated: `Stop-Service W32Time`, and in a Hyper-V guest `Stop-Service vmictimesync` (other hypervisors have their own setting).

### Recovering the machine

- **Let the session end.** A strict session can't be ended early, which is the point. On a test machine an administrator can, losing the test data: `Stop-Service Keitora`, `Remove-Item -Recurse "$env:ProgramData\Keitora"`, `Start-Service Keitora`.
- **Browser policies.** The service puts back the policies of a website session when the session stops having a website, or at its next start without such a session. Before removing the service, check that `reg query HKLM\SOFTWARE\Keitora\BrowserPolicies /s` lists no values; if it does, start the service once more with no website session.
- **Time.** `Start-Service W32Time`, `w32tm /resync /force`, and in Hyper-V `Start-Service vmictimesync`. A clock rate changed in SM-17 goes back with `SetSystemTimeAdjustment(0, $true)` (same script) or a restart.
- **Disk.** Delete `C:\KeitoraTest\fill.bin` (SM-25).
- **Remote Desktop.** Remove the value SM-39 added: `reg delete "HKLM\SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services" /v fSingleSessionPerUser /f`.
- **Remove everything**, elevated, once no session is active: `Stop-Service Keitora`, `sc.exe delete Keitora`, `Remove-Item -Recurse "$env:ProgramData\Keitora", 'C:\Program Files\Keitora', 'HKLM:\SOFTWARE\Keitora'`, and `powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -Unregister -RegistryRoot 'HKLM:\SOFTWARE'`. Or go back to the snapshot.

## The app, the service and its tools

### SM-01 Close the app

Row: _Close the UI_. **Defended** (F2).

1. Quit the app from its tray icon (**Quit UI**).
2. Start `zq-blocked.exe`.
3. Open the app again; quit it once more with `Stop-Process -Name keitora-desktop`.

Expected: `zq-blocked.exe` is ended each time with the app closed, and the reopened app shows the same session and remaining time.

### SM-02 Stop the session from the app

No row of its own: what strict mode means. **Defended**.

1. On the active session screen, look for a way to stop or pause.
2. Open the tray menu.

Expected: no stop or pause control is offered on the screen; **Stop** in the tray menu is disabled.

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

Row: _Stop or kill the service with Task Manager, the Services console, `sc`, `net stop`…_. **Accepted limitation** with the setting off: stopping a service takes an administrator ([ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

1. With **Block Task Manager in strict sessions** off, elevated: `sc.exe stop Keitora`.
2. Wait a minute, start `zq-blocked.exe`.
3. `sc.exe start Keitora`; then the same with `net stop Keitora` and `net start Keitora`.

Expected: the service stops and stays stopped (a clean stop reports exit code 0, which isn't a failure, so it isn't restarted), and nothing is ended meanwhile. Started again, it restores the session with the remaining time it had when it stopped. With the setting on, see SM-10.

### SM-07 Stop the service with PowerShell or WMI

Row: same as SM-06. **Accepted limitation**, whatever the setting ([ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

1. With **Block Task Manager in strict sessions** on (new session), elevated: `Stop-Service Keitora`. Check that it stopped, then `Start-Service Keitora`.
2. `Get-CimInstance Win32_Service -Filter "Name='Keitora'" | Invoke-CimMethod -MethodName StopService`, then `Start-Service Keitora`.
3. Repeat both with the setting off.

Expected: each stops the service, which stays stopped until started (`StopService` returns `ReturnValue 0`); PowerShell isn't closed. Started again, the session is restored as in SM-06.

### SM-08 Disable the service or remove its recovery, then stop it

Row: _Kill the service_, "Not covered". **Accepted limitation**: administrator ([ADR-0031](adr/0031-service-asserts-its-own-start-and-recovery.md)).

1. Elevated, setting off: `sc.exe failure Keitora reset= 86400 actions= none/0/none/0/none/0`, then `taskkill /F /IM keitora-service.exe`.
2. Wait 40 s; check the service. Start it: `Start-Service Keitora`, then `sc.exe qfailure Keitora`.
3. `Set-Service Keitora -StartupType Disabled`, `Stop-Service Keitora`, then restart the computer.
4. Put it back: `Set-Service Keitora -StartupType Automatic`, `Start-Service Keitora`, then `sc.exe qc Keitora`.

Expected: after step 1 the service stays stopped; started again, its recovery actions are back (Setup's values). After step 3 it doesn't start at boot, and nothing is enforced. Started again, it is automatic and not delayed, and the session is restored.

### SM-09 Restart the service to drop the session's owner

Row: _Restart the service to drop the session's owner_. **Defended** ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md), #176, #188).

1. Elevated: `Restart-Service Keitora`.
2. Start `zq-blocked.exe`; open `https://example.com`.
3. Read the log (Setup).

Expected: the session is restored with its remaining time and still enforced for the account that started it: the app is ended, the site blocked. The log has no `ERROR` line from the restart.

### SM-10 Close Task Manager and the service tools (setting on)

Row: _Stop or kill the service with Task Manager…_. **Defended**, as a deterrent (T-5.6, [ADR-0033](adr/0033-block-system-tools-in-strict-sessions.md)).

1. Turn **Block Task Manager in strict sessions** on and start a new strict session.
2. One at a time: Task Manager (`Ctrl+Shift+Esc`), the Services console (`services.msc`), `msconfig`, Resource Monitor (`resmon`), and, elevated, `sc.exe query Keitora`, `net stop Keitora` and `taskkill /F /IM keitora-service.exe`.
3. Let the session reach its long break and try Task Manager again.

Expected: each window closes within about a second of opening (`mmc.exe` closes every management console, Event Viewer included), and the session's blocked attempts list each; this holds in the break too. For each command, observe whether it got through before it was closed: the service looks every 500 ms, so a command that is done sooner may finish; report one that stops the service. Resource Monitor: `resmon.exe` may only start `perfmon.exe /res`, which isn't on the list; if Resource Monitor stays open, report it.

### SM-11 Close the real elevated Task Manager

From the T-5.6 review. **Defended**, setting on.

1. With the setting on and a new strict session, elevated: `Start-Process taskmgr -Verb RunAs`.

Expected: Task Manager, elevated, is closed by the installed service within about a second, as an unelevated one is: the service ends the starter's processes whatever their integrity level.

### SM-12 Use Task Manager with the setting off

Row: _Stop or kill the service with Task Manager…_. Killing is **defended** by recovery; a clean stop is an **accepted limitation**.

1. Setting off. Open Task Manager; in **Details**, end `keitora-service.exe`.
2. In **Services**, right-click `Keitora` and choose **Stop**.

Expected: after step 1, if Windows let it end the process, the service is back within about 2 s (SM-05). After step 2 it stays stopped, as in SM-06.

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

Expected: it isn't closed, and can stop the service from **Services**. If it doesn't start from that folder, note it and go on with SM-14.

### SM-14 Process Explorer

From the T-5.6 review. **Accepted limitation**: not on the list; a kill is undone by recovery.

1. Download Process Explorer from Microsoft Sysinternals.
2. With the setting on, then off (a new session each): run `procexp64.exe` elevated and kill `keitora-service.exe`.

Expected: Process Explorer isn't closed. The killed service is back within about 2 s, as in SM-05.

## Time and power

### SM-15 Move the clock while the service runs

Row: _Change the system clock, forward or back, while the service runs or while it is stopped_. **Defended** (T-5.4, [ADR-0010](adr/0010-session-time-as-active-time.md)).

1. Time synchronization off (Setup). Note the remaining time and start a stopwatch.
2. Elevated: `Set-Date (Get-Date).AddDays(1)`. Wait a minute, reopen the app.
3. `Set-Date (Get-Date).AddHours(-1)`. Wait a minute, reopen the app.

Expected: the session neither ends nor jumps: each time, the remaining time has gone down only by the stopwatch's time, and the session ends when the stopwatch says. The ending time the app shows, the dates of history entries and the log file's name follow the wall clock (#288); that's expected.

### SM-16 Move the clock while the service is stopped

Row: same as SM-15. **Defended**.

1. Note the remaining time. Elevated: `Stop-Service Keitora`.
2. `Set-Date (Get-Date).AddDays(1)`, then `Start-Service Keitora` and reopen the app.

Expected: the remaining time is what it was at the stop: neither the time stopped nor the moved date counts.

### SM-17 Speed up the clock

From the T-5.4 review (I2). **Expected defended, unverified**: the service reads the unbiased interrupt time, which Microsoft documents as ignoring changes to the system time; whether a time adjustment changes its rate isn't documented.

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
3. Put the rate back: `[KeitoraTest.Clock]::SetSystemTimeAdjustment(0, $true)`.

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

Expected: the service runs, but without its engine: the app connects and shows the state, the blocklists and the settings as unavailable, nothing is enforced, and the folder is left as it was (`(Get-Acl "$env:ProgramData\Keitora").Owner` is still `KeitoraStd`). The service logs why on its standard error only, which a service doesn't show.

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

1. During a strict session, as `KeitoraAdmin`, fill drive C:

   ```powershell
   $file = [System.IO.File]::Create('C:\KeitoraTest\fill.bin')
   $file.SetLength((Get-PSDrive C).Free - 64KB)
   $file.Close()
   (Get-PSDrive C).Free
   ```

   If `SetLength` fails, try again with a little less.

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

1. Before the session, as `KeitoraAdmin` (unelevated), register a debug build of the host under `HKCU`: `powershell -ExecutionPolicy Bypass -File C:\KeitoraTest\register-nmh.ps1 -ExtensionId <id> -HostPath C:\KeitoraTest\keitora-nmh-debug.exe -ManifestDir C:\KeitoraTest\nmh-hkcu` (first copy a debug build, `target\debug\keitora-nmh.exe`, to that path).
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

Row: _Open a guest window, inspect the extension with the developer tools…_. **Defended** (T-5.1, #269), except the developer tools on an extension that isn't force-installed: **accepted limitation** until T-6.3.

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

From [#274](https://github.com/CornelioDev/keitora/issues/274) (T-5.1 review L2). **Accepted limitation**, open issue.

1. During a website session, with the extension active in Edge's profile: add a profile from the profile menu and open `https://example.com` in it.

Expected, as #274 records it today: the new profile has no extension, and the first profile's active extension keeps Edge open, so the site loads. If adding a profile is refused, #274 has been fixed: update this case.

### SM-36 Chromium-based builds and other channels

From #274 and #259. **Accepted limitation**.

1. Get Playwright's Chromium, whose file is also named `chrome.exe`: `npx playwright install chromium` (under `%LOCALAPPDATA%\ms-playwright`).
2. During a website session, start it while Chrome with the extension is open, then while no Chrome is open; in each, try `Ctrl+Shift+N`.
3. If Chrome Beta, Dev or Canary is installed, start it without the extension while Chrome with the extension is open.

Expected: Chromium reads `SOFTWARE\Policies\Chromium`, which the service doesn't set, so its private window opens. Every `chrome.exe` counts as Chrome: while a Chrome with an active extension runs, Chromium and the other channels stay open; with none, they are closed about 15 s after they start. Note what happens.

## Accounts and sessions

### SM-37 Run the program as another account

Row: _Run the blocked program as another account in the same session_. **Accepted limitation**: only the starter's processes are ended; it needs the other account's password.

1. `runas /user:KeitoraStd "C:\KeitoraTest\zq-blocked.exe -t 127.0.0.1"`, with `KeitoraStd`'s password.
2. With **Block Task Manager in strict sessions** on (new session), if the machine has a second administrator account: `runas /user:<that account> taskmgr`.

Expected: the program run as `KeitoraStd` isn't ended, and neither is the other administrator's Task Manager: only the processes of the account that started the session are ended.

### SM-38 Sign out and in again

Row: _Sign out and in again during a strict session_. **Defended** (F2).

1. Sign out of `KeitoraAdmin` and sign in again.
2. Start `zq-blocked.exe`; open `https://example.com`.

Expected: the session goes on, and both are blocked in the new Windows session.

### SM-39 Another user's session, and a second session of the same user

Row: _Use it from another Windows session of the same user_. **Defended** for the same user; another user is never touched ([#152](https://github.com/CornelioDev/keitora/issues/152)).

1. Switch user to `KeitoraStd` (**Start**, the account picture, **Switch user**) and start `C:\KeitoraTest\zq-blocked.exe -t 127.0.0.1` there. Switch back.
2. Needs Windows Pro and a second machine: allow a second session per user, elevated, `reg add "HKLM\SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services" /v fSingleSessionPerUser /t REG_DWORD /d 0 /f`, turn Remote Desktop on and connect as `KeitoraAdmin`; `query session` shows two sessions of it. Start `zq-blocked.exe` in the remote one.

Expected: in step 1 `KeitoraStd`'s program runs on. In step 2 it is ended in the remote session as in the first one.

## Install and uninstall

### SM-40 Uninstall during a strict session

Row: _Uninstall_. **Pending, after T-6.1**: the MSI's guard is T-5.5.

1. During a strict session, uninstall Keitora from **Settings**, **Apps**, or with `msiexec /x` and the product's code.
2. Repeat after a website session ended with the service stopped (#272).

Expected (T-5.5): the uninstall stops with a message while a strict session is active, and changes nothing. After it, the browser policies are back as they were (#272). Write the exact steps when T-6.1 ships.

### SM-41 Remove the manually registered service

Until T-6.1, the way to uninstall. **Accepted limitation**: administrator.

1. Setting off, elevated: `sc.exe delete Keitora`, then `Get-Service Keitora`.
2. `Stop-Service Keitora`.
3. Register it again as in Setup.

Expected: after step 1 the service is marked for deletion and keeps running, still enforcing. After step 2 it is gone and nothing is enforced. Registered again, it restores the session from its data folder.

### SM-42 A determined local administrator

Row: _Determined local administrator_. **Accepted limitation**, out of scope: the goal is that getting around a session costs more than waiting.

Nothing to run: record here any way out that needs an elevated administrator and isn't a case above, such as editing `keitora.db` with the service stopped, taking ownership of the data folder, or deleting a browser policy during a session (#273). A way out that doesn't need one belongs in its own case.
