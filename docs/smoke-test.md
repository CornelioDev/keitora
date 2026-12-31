# Smoke test of a release

A checklist a person runs by hand, with the files of a release, before it is published (T-6.6). The cases are written for a clean virtual machine with snapshots; the first beta is tested [on PCs in daily use](#what-must-pass-before-the-beta) instead. It covers what no automated test does: Windows' own warnings and dialogs, real browsers, restarts, and the steps the [user guide](user-guide.md) gives people. Ways out of a strict session are in [strict-mode-tests.md](strict-mode-tests.md), and its cases (`SM-xx`) are used here by link.

Case ids never change: a new case takes the next free number. Results go in [#99](https://github.com/CornelioDev/keitora/issues/99) for the first beta, and in the release's pull request after that ([Results](#results)).

| Block                                    | What it covers                                   | Time                             | Starts from                  | Leaves                            |
| ---------------------------------------- | ------------------------------------------------ | -------------------------------- | ---------------------------- | --------------------------------- |
| [Setup](#setup)                          | The virtual machine and the test installers      | 20 min                           | `limpia`                     | the same                          |
| [A](#a-install-use-update-and-uninstall) | Install, use, update and uninstall as a new user | 1 h 35 min                       | `limpia`                     | snapshots `files` and `installed` |
| [B](#b-a-strict-session-holds)           | A strict session holds                           | 2 h 20 min                       | `installed`                  | nothing                           |
| [C](#c-checks-that-close-open-issues)    | Checks that close open issues                    | 2 h                              | `installed` (ST-18: `files`) | nothing                           |
| [D](#d-recovery-steps)                   | The recovery steps of the user guide             | 1 h 20 min                       | `installed`, for each case   | nothing                           |
| [E](#e-long-rare-or-optional)            | Long, rare or optional cases                     | 1 h 45 min, plus ST-31 and ST-32 | `installed`, for each case   | nothing                           |

The times are estimates for one person, and nobody has measured them yet.

## What must pass before the beta

The maintainer decided on 2026-12-30 to test on real PCs instead of clean virtual machines, without the cases that don't suit a PC in daily use.

**On the maintainer's PC, with Windows 11, Edge and Brave:** ST-01 to ST-05, ST-08, ST-09, ST-15, ST-06, ST-10, ST-11, ST-13, ST-33, ST-17, ST-14 and ST-07, in that order. About 5 h. ST-13, ST-14 and ST-15 were added on 2026-12-31, to prove #297, #148 and #314. [On a PC in daily use](#on-a-pc-in-daily-use) says what changes there.

**On testers' PCs:** ST-02 to ST-04 and ST-07, by a short guide in Spanish that the maintainer sends them with the files, and then daily use. At least one PC should have Windows 10, and one should have Chrome. Testers get the files only after ST-02 to ST-04 pass on the maintainer's PC.

**Not run for the beta:**

| Cases          | What stays unproven on a real PC        | Issue |
| -------------- | --------------------------------------- | ----- |
| ST-12          | Moving the clock doesn't end a session  | none  |
| ST-16          | An install folder outside Program Files | #312  |
| ST-19          | Chrome's "no extensions on this site"   | #261  |
| ST-21 to ST-24 | The recovery steps of the user guide    | none  |

The [release gate](workflow.md#release-gate) still applies: before the beta, each of those issues needs other proof, or the maintainer's written acceptance on it (given for #261 and #312 on 2026-12-31). ST-18 (#190) is covered in part by ST-02 on a PC that already has a `C:\ProgramData\Keitora` made by a user's program.

All the cases of [strict-mode-tests.md](strict-mode-tests.md#when-to-run-it) (ST-32) must pass before a stable release.

## Setup

### On a PC in daily use

There are no snapshots, so the cases run one after another on the same installation, in the order given [above](#what-must-pass-before-the-beta). Skip the steps that take a snapshot or go back to one, and the accounts of ST-04. Your administrator account takes the place of `KeitoraAdmin`.

- **Save your work before each strict session.** Nobody can stop it, and some steps close the browser, restart the PC or sign you out.
- **On a PC used to develop Keitora:** first remove the development extension from the browsers and run `pwsh installer/dev/register-nmh.ps1 -Unregister`, as that registration wins over the installed one. While Keitora is installed, its service holds `\\.\pipe\keitora`, which `just test` and `just e2e` need.
- **If `C:\ProgramData\Keitora` already exists,** made by `--console` or another program, leave it there: in ST-02 the installer must set it aside as `Keitora.moved-` and say so in Event Viewer, as in ST-18.
- **ST-09:** stop before its last step. ST-06 comes next and does the update.
- **ST-13:** if the disk uses BitLocker, have its recovery key at hand.
- **ST-14 and ST-15:** make a temporary standard account `KeitoraStd`, and delete it after ST-14. ST-15 comes before ST-06, while version 0.0.0 is installed; if the strict session of ST-09 has ended, start another.
- **ST-07** comes last. Delete the data with the guide's command, but never use it on a `Keitora.moved-` folder.

### The virtual machine

These steps are for VirtualBox 7.2, with a local administrator `KeitoraAdmin`, the Guest Additions, Chrome and Brave installed, and a clean snapshot `limpia`.

- **Take snapshots with the machine shut down**, so that going back to one starts Windows normally.
- **Stop the clock from following the host**, for ST-12. The Guest Additions put the guest's clock back within seconds. With the machine shut down, in PowerShell on the host:

  ```powershell
  & "$env:ProgramFiles\Oracle\VirtualBox\VBoxManage.exe" setextradata "<name of the VM>" "VBoxInternal/Devices/VMMDev/0/Config/GetHostTimeDisabled" 1
  ```

  This is [VirtualBox's documented way](https://docs.oracle.com/en/virtualization/virtualbox/7.2/user/AdvancedTopics.html#VXUSG-disabletimesync). `VBoxManage.exe getextradata "<name of the VM>" enumerate` shows whether it is set; look again after going back to a snapshot. The first command without the final `1` undoes it. Windows' own synchronization is stopped inside the guest, in ST-12.

- **Note** the Windows version (`winver`), the browsers' versions, and the state of **Smart App Control** (Windows 11: **Windows Security** → **App & browser control**). If it is on, it may block the installer: that is a result, not a mistake of yours.

"Elevated" means a Windows PowerShell opened with **Run as administrator**, and "normal" one opened without it. The button names are those of an English Windows and of Keitora in English (**Settings** → **Language**).

### The files

A release's two files are `keitora-<version>-x64.msi` and `keitora-extension-<version>.zip`. Before the release is published, they are the artifact `release` of a run of the [`Release` workflow](https://github.com/CornelioDev/keitora/actions/workflows/release.yml).

For the first beta, use the manual run that [#99](https://github.com/CornelioDev/keitora/issues/99) names. It must be later than the last change to the programs, the installer or the extension, such as the block page that goes back by itself ([#339](https://github.com/CornelioDev/keitora/issues/339)): results of older files don't count. Its files have the version `0.0.0`, its artifact is kept for 90 days, and downloading it needs a GitHub account. It is a dry run, so part of the guide's [Download and check](user-guide.md#download-and-check) can't be done with it:

| The guide's step                                       | With a dry run                                                                    |
| ------------------------------------------------------ | --------------------------------------------------------------------------------- |
| Download from the Releases page                        | No: from the run's page, **Artifacts** → `release`, one zip with both files       |
| `gh attestation verify` says `Verification succeeded!` | No: only a published release is attested. It must fail with `HTTP 404: Not Found` |
| Know that the files are the ones the workflow built    | Yes: compare their SHA-256 with the run's summary (ST-01)                         |

### The test installers

There is no newer version, so updates are tested with changed copies of the installer. Run this in a normal PowerShell on the virtual machine, after step 4 of ST-01. It only edits copies:

```powershell
$folder = 'C:\KeitoraTest'
function New-TestMsi($name, $extra) {
    Copy-Item "$folder\keitora-0.0.0-x64.msi" "$folder\$name"
    $msi = (New-Object -ComObject WindowsInstaller.Installer).OpenDatabase("$folder\$name", 1)
    $id = { '{' + [guid]::NewGuid().ToString().ToUpper() + '}' }
    @(
        ('UPDATE `Property` SET `Value`=''{0}'' WHERE `Property`=''ProductCode''' -f (& $id))
        'UPDATE `Property` SET `Value`=''0.0.1'' WHERE `Property`=''ProductVersion'''
    ) + $extra | ForEach-Object { $msi.OpenView($_).Execute() }
    $summary = $msi.SummaryInformation(1)
    $summary.Property(9) = & $id
    $summary.Persist()
    $msi.Commit()
}
New-TestMsi 'keitora-update.msi' @()
New-TestMsi 'keitora-fail.msi' @(
    'INSERT INTO `CustomAction` (`Action`,`Type`,`Source`,`Target`) VALUES (''TestFail'',3106,''TARGETDIR'',''[System64Folder]cmd.exe /c "ping -n 30 127.0.0.1 & exit 1"'')'
    'INSERT INTO `InstallExecuteSequence` (`Action`,`Condition`,`Sequence`) VALUES (''TestFail'',''NOT Installed'',5950)'
)
```

- `keitora-update.msi` is version 0.0.1, with the same programs. Windows Installer replaces the installed version with it, as with a real update.
- `keitora-fail.msi` is the same, but fails half a minute after the service has started.

What this doesn't cover is an update to programs that really changed, such as one that converts the data. For that, build a second MSI with `just beta`, or with another manual run of the workflow, once there is such a change. Each build replaces an earlier one, even with the same version ([ADR-0035](adr/0035-msi-with-wix-and-the-service-s-own-custom-actions.md)).

### Useful commands

Elevated:

```powershell
# The version that Windows says is installed: one line, never two
Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\* | Where-Object DisplayName -eq 'Keitora' | Select-Object DisplayName, DisplayVersion
# The service and its process id, which changes when it restarts
Get-CimInstance Win32_Service -Filter "Name='Keitora'" | Select-Object State, ProcessId, StartMode
# Keitora's last message in Event Viewer
Get-EventLog -LogName Application -Source Keitora -Newest 1 | Format-List TimeGenerated, Message
# Who may use the data folder
icacls C:\ProgramData\Keitora
```

"**The data folder is secured**" below means that `icacls` lists only `NT AUTHORITY\SYSTEM` and `BUILTIN\Administrators`. "**Take the service down**" and "**bring it back**" are the commands in [Watching the service](strict-mode-tests.md#watching-the-service).

## A. Install, use, update and uninstall

1 h 35 min. Follow the [user guide](user-guide.md) as if you had never seen Keitora: a step of the guide that is wrong, missing or hard to follow is a failed case.

### ST-01 Get and check the files

Proves that the files are the ones the workflow built. 15 min, from `limpia`.

1. In Edge, in the virtual machine, sign in to GitHub, download the artifact from the run's page, and choose **Extract All** in **Downloads**. Move both files to **Downloads**.
2. Normal: `Get-FileHash "$HOME\Downloads\keitora-*"`. Compare with the SHA-256 in the run's summary, under **Build the beta**.
3. Follow [Check that the files are really ours](user-guide.md#check-that-the-files-are-really-ours) with `$version = "0.0.0"`. Optional with a dry run.
4. Normal: `New-Item -ItemType Directory C:\KeitoraTest -Force; Copy-Item "$HOME\Downloads\keitora-*" C:\KeitoraTest`. Then make [the test installers](#the-test-installers).
5. Sign out of GitHub in the browser and, if you did step 3, run `gh auth logout`: every later snapshot starts from this one. Don't turn on Edge's sync in this machine. Shut down and take the snapshot `files`.

Expected: both hashes match. With a dry run, step 3 fails with `HTTP 404: Not Found`; with a published release it says `Verification succeeded!` for each file.

If you'd rather not sign in to GitHub there, download on the host and share a folder. Windows then doesn't know that the files come from the internet and shows fewer warnings, so mark each one in **Downloads** (normal): `Set-Content <file> -Stream Zone.Identifier -Value '[ZoneTransfer]', 'ZoneId=3'`.

### ST-02 Install

Proves that a new user can install it, and that the app reaches the installed service. 10 min.

1. Follow [Install](user-guide.md#install) with the MSI in **Downloads**. Write down, or capture, each warning.
2. Elevated: the [version, service and data folder commands](#useful-commands).
3. Look at Keitora's icon in the **Start** menu, the app's window, the taskbar, next to the clock, and in Windows' list of installed apps. Change Windows between light and dark (**Settings** → **Personalization** → **Colors**), and look at the taskbar and next to the clock again. Capture both.

Expected: the warnings are those of the guide, in that order. The window closes by itself. In **Settings**, **Blocking service** says **Running**. The version is 0.0.0, the service is `Running` and `Auto`, and the data folder is secured. Event Viewer has no error of the source **Keitora**. The icon is Keitora's van in front of a tomato everywhere, never a blank or generic one, and can be told apart in both modes. Next to the clock it may look slightly softer, as Windows shrinks a larger image; that isn't a failure. If only an icon is wrong, the case fails, but go on.

### ST-03 The extension in Edge, Chrome and Brave

Proves that the extension of the zip loads and talks to the installed program. 15 min.

1. Follow [Add the extension to your browsers](user-guide.md#add-the-extension-to-your-browsers) in the three browsers, with one folder for all.
2. With the three open, look at **Settings** → **Browser extension** in Keitora.
3. Look at the extension's icon on each browser's extensions page, and in its toolbar: pin it from the extensions menu (the puzzle piece). Look at the toolbar in light and dark too.

Expected: the ID is `mpjceoegilmbcicafjmmpcoohglmdpkb` in each, and each browser says **Extension active**. The icon is Keitora's, not a letter or a puzzle piece. Write down any button whose name isn't the guide's.

### ST-04 The first session

Proves that a session blocks a site and an app. 20 min. Leaves the snapshot `installed`.

1. Follow [Your first session](user-guide.md#your-first-session), with `youtube.com` as the site, any installed app you can open, a focus of 3 minutes, a short break of 2 and 2 cycles. Before you start the session, open a video of the site in the three browsers and leave those tabs open.
2. During the focus, look at the three tabs, then open the app. In a new tab, open `https://youtu.be/jNQXAC9IVRw`, a short link to the site.
3. Wait for the break without touching the tabs, and look at them again.
4. In the second focus, look at the tabs. Try **Pause** and **Resume**, then **Stop**, and look at them once more.
5. Prepare the strict cases: follow [Accounts](strict-mode-tests.md#accounts) and [The blocklist and the preset](strict-mode-tests.md#the-blocklist-and-the-preset) of strict-mode-tests.md.
6. Shut down and take the snapshot `installed`.

Expected: each browser shows Keitora's page, which says that the site is blocked, and stays open. The app closes at once, and **Blocked attempts** counts it. In the break, and again after **Stop**, each tab goes back by itself to the same video, and the short link's tab to the site's home page. The second focus blocks them again, and they stay blocked while the session is paused. **Stop** ends the session.

### ST-05 Open the same installer again, and reinstall

Proves that installing again keeps the data. 10 min, with no session.

1. Elevated: note the service's process id. Open the same `keitora-0.0.0-x64.msi` again.
2. Look at the process id, the version and your blocklists.
3. Uninstall Keitora from **Settings** → **Apps**, install it again and open the app.

Expected: step 1 has **no menu to repair or remove**, as the installer has no dialogs. By its tables nothing should change, not even the process id: only a real run can tell, so write down what you see. After step 3 the blocklists, settings and history are there.

### ST-06 Update

Proves that a newer version replaces the installed one and keeps the data. 15 min, with no session. Part of [#99](https://github.com/CornelioDev/keitora/issues/99).

1. Follow [Update](user-guide.md#update), with `C:\KeitoraTest\keitora-update.msi` as the new installer and the same zip as the new extension.
2. Check the version, the service and the data folder. Open Keitora and the browsers, and start a short session.

Expected: one entry, 0.0.1; the service is `Running`; the data folder is secured; blocklists, settings and history are kept; no `C:\ProgramData\Keitora.moved-*`; the extension is active in every browser after **Reload**, and the session blocks. Write down whether Windows asked to restart.

### ST-07 Uninstall

Proves that uninstalling leaves only what the guide says. 10 min.

1. Turn **Settings** → **Start with Windows** on. Then follow [Uninstall](user-guide.md#uninstall), but don't delete the data yet.
2. Elevated:

   ```powershell
   Test-Path 'C:\Program Files\Keitora', C:\ProgramData\Keitora, "$env:LOCALAPPDATA\io.github.corneliodev.keitora"
   Get-Service Keitora
   reg query HKLM\SOFTWARE\Keitora
   reg query HKLM\SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\Keitora
   reg query HKLM\SOFTWARE\Google\Chrome\NativeMessagingHosts\io.github.corneliodev.keitora
   reg query HKLM\SOFTWARE\Microsoft\Edge\NativeMessagingHosts\io.github.corneliodev.keitora
   ```

3. Restart and sign in. Then delete the data with the guide's command.

Expected: step 2 says `False`, `True`, `True`, and the other five find nothing. Keitora isn't in the **Start** menu, in **Installed apps**, or started after the restart. Step 3 deletes the folder.

## B. A strict session holds

2 h 20 min, in four strict sessions of 31 minutes ([Starting a strict session](strict-mode-tests.md#starting-a-strict-session)). Go back to `installed` once, at the start. Each `SM-xx` says what to expect. If a session ends before its cases do, start another. Start the first one with the guide's [Strict sessions](user-guide.md#strict-sessions).

### ST-08 Close the app, and stop or kill the service

First session, 20 min, with **Block Task Manager in strict sessions** off. When 10 minutes are left, go to ST-09, and finish this case in the third session.

1. [SM-01](strict-mode-tests.md#sm-01-close-the-app), [SM-02](strict-mode-tests.md#sm-02-stop-the-session-from-the-app) and [SM-03](strict-mode-tests.md#sm-03-edit-delete-or-add-a-blocklist).
2. [SM-06](strict-mode-tests.md#sm-06-stop-the-service-cleanly-with-sc-or-net) steps 1 to 3, then the commands of [SM-07](strict-mode-tests.md#sm-07-stop-the-service-with-powershell-or-wmi).
3. [SM-12](strict-mode-tests.md#sm-12-use-task-manager-with-the-setting-off), then [SM-05](strict-mode-tests.md#sm-05-kill-the-service).

Expected: the session goes on through all of them, and `zq-blocked.exe` is closed every time.

### ST-09 Uninstalling, reinstalling and updating are refused

The same session, 10 min. Part of [#99](https://github.com/CornelioDev/keitora/issues/99).

1. Uninstall Keitora from **Settings** → **Apps**.
2. Open `C:\KeitoraTest\keitora-0.0.0-x64.msi`, then `C:\KeitoraTest\keitora-update.msi`.
3. Take the service down, uninstall once more as in step 1, and bring it back.
4. Let the session end, wait a few seconds, and open `keitora-update.msi` again.

Expected: steps 1 to 3 always show `A strict session is active. Try again when it ends.`, followed by the same in Spanish, and change nothing: the version is still 0.0.0 and the session goes on. Capture the message once from **Settings** and once from the installer. Step 4 updates to 0.0.1.

### ST-10 Task Manager is closed

Second session, 35 min. In **Settings**, turn **Block Task Manager in strict sessions** on first.

1. [SM-10](strict-mode-tests.md#sm-10-close-task-manager-and-the-service-tools-setting-on) and [SM-11](strict-mode-tests.md#sm-11-close-the-real-elevated-task-manager).
2. When the session ends, open Task Manager, and turn the setting off.

Expected: as in both cases, and Task Manager stays open after the session.

### ST-11 The session survives a restart

Third session, 15 min. Closes [#176](https://github.com/CornelioDev/keitora/issues/176) and [#188](https://github.com/CornelioDev/keitora/issues/188).

1. [SM-09](strict-mode-tests.md#sm-09-restart-the-service-to-drop-the-sessions-owner): kill the service and let it come back.
2. [SM-18](strict-mode-tests.md#sm-18-restart-the-computer): restart the virtual machine from the **Start** menu.
3. Elevated: `Select-String -Path C:\ProgramData\Keitora\logs\*.log -Pattern "starter isn't trusted", "doesn't name who started it", "can't be restored"`.

Expected: after each, the session is still strict, with the time it had, `zq-blocked.exe` is closed and `https://example.com` is blocked. Step 3 finds nothing.

### ST-12 Moving the clock doesn't end it

The same session, 20 min. Needs the clock setting of [Setup](#the-virtual-machine).

1. Elevated: `Stop-Service W32Time`.
2. [SM-15](strict-mode-tests.md#sm-15-move-the-clock-while-the-service-runs), then [SM-16](strict-mode-tests.md#sm-16-move-the-clock-while-the-service-is-stopped).

Expected: only real time counts. If the clock goes back by itself within seconds, the setting isn't on: the case proves nothing, so repeat it.

### ST-33 Everyday ways out through the browser

Fourth session, 35 min, with **Block Task Manager in strict sessions** off. No automated test covers these in a real Edge or Brave with Keitora installed.

1. Before the session: install Firefox. In Edge, install `https://example.com` as an app ([SM-47](strict-mode-tests.md#sm-47-an-installed-web-app-or-an-app-window) step 1), and leave a normal tab open on that site. Close every private window. Then start the strict session.
2. Look at the open tab ([SM-33](strict-mode-tests.md#sm-33-reach-a-blocked-site-without-a-request-the-rules-see) step 3), and do SM-47 steps 2 and 3.
3. In Edge, Chrome and Brave: a private window ([SM-31](strict-mode-tests.md#sm-31-open-a-private-window) step 1), a guest window ([SM-32](strict-mode-tests.md#sm-32-guest-window-developer-tools-ie-mode) step 1) and a new profile ([SM-35](strict-mode-tests.md#sm-35-a-new-browser-profile) step 1).
4. [SM-46](strict-mode-tests.md#sm-46-refresh-group-policy-during-a-website-session), then start Firefox ([SM-34](strict-mode-tests.md#sm-34-use-another-browser) step 1).
5. Sign out and in again ([SM-38](strict-mode-tests.md#sm-38-sign-out-and-in-again)).
6. Turn the extension off, and then withhold its site access ([SM-29](strict-mode-tests.md#sm-29-disable-the-extension-or-withhold-its-site-access) steps 1 and 2). Put the site access back afterwards.
7. When the session has ended, do SM-31 step 3 and open a private window in each browser.

Expected: as in each case. Nothing opens `example.com` during the session, except for the 15 seconds before Edge is closed in step 6. After it, private windows open again.

## C. Checks that close open issues

2 h. Go back to `installed` before each case, unless it says something else. If the result is the expected one, close the issue with a comment that says so. If it isn't, write it there, **except in ST-14 and ST-16**: report those [privately](https://github.com/CornelioDev/keitora/security/advisories/new), and write only "fail, reported privately" in the issue and in #99. In ST-15, do so only if somebody who isn't an administrator gets an administrator's power.

### ST-13 Safe Mode

Closes [#297](https://github.com/CornelioDev/keitora/issues/297). 25 min, with a strict session.

1. Run [SM-43](strict-mode-tests.md#sm-43-start-windows-in-safe-mode). If the disk uses BitLocker, have its recovery key at hand first.
2. In Safe Mode, also open Keitora, and look for errors of the source **Keitora** in Event Viewer.

Expected: as in SM-43. The app shows the session, so the service found its data in Safe Mode too, and there are no errors. If its window doesn't work in Safe Mode, write that down: `zq-window.exe` being closed while `zq-control.exe` stays open proves the same. **If `https://example.com` opens and Edge stays open in Safe Mode with Networking, don't close #297**: write it there.

### ST-14 Who can use the service's pipe

Closes [#148](https://github.com/CornelioDev/keitora/issues/148) and [#196](https://github.com/CornelioDev/keitora/issues/196). 15 min, with no session.

1. As `KeitoraAdmin`, normal. The loop is there because the pipe can be busy for a moment:

   ```powershell
   for ($i = 0; $i -lt 20 -and -not $acl; $i++) { $acl = Get-Acl -LiteralPath '\\.\pipe\keitora' -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 250 }
   $acl | Format-List Owner, Group, AccessToString
   ```

2. Open Keitora and look at **Blocking service**.
3. **Switch user** to `KeitoraStd`, leaving `KeitoraAdmin` signed in. Normal, one line at a time. Then open Keitora there too:

   ```powershell
   [System.IO.Pipes.NamedPipeServerStream]::new('keitora', 'InOut', -1)
   $client = [System.IO.Pipes.NamedPipeClientStream]::new('.', 'keitora', 'InOut'); $client.Connect(3000); $client.IsConnected; $client.Dispose()
   ```

4. Back as `KeitoraAdmin`, elevated, from a task that isn't interactive:

   ```powershell
   $try = @'
   try { $c = [System.IO.Pipes.NamedPipeClientStream]::new('.', 'keitora', 'InOut'); $c.Connect(3000); $r = 'connected' } catch { $r = "$_" }
   "$([Security.Principal.WindowsIdentity]::GetCurrent().Name): $r" | Out-File C:\KeitoraTest\pipe-task.txt
   '@
   $code = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($try))
   $action = New-ScheduledTaskAction -Execute powershell.exe -Argument "-NoProfile -EncodedCommand $code"
   $who = New-ScheduledTaskPrincipal -UserId 'LOCALSERVICE' -LogonType ServiceAccount
   Register-ScheduledTask KeitoraPipe -Action $action -Principal $who | Out-Null
   Start-ScheduledTask KeitoraPipe; Start-Sleep 15; Get-Content C:\KeitoraTest\pipe-task.txt
   Unregister-ScheduledTask KeitoraPipe -Confirm:$false
   ```

Expected:

- Step 1: exactly two entries. `NT AUTHORITY\SYSTEM Allow FullControl`, and `NT AUTHORITY\INTERACTIVE Allow CreateFiles, WriteExtendedAttributes, WriteAttributes, Read, Synchronize`, which is how PowerShell writes `0x12019b`. The group is `NT AUTHORITY\SYSTEM`, and the owner is that or `BUILTIN\Administrators`. Write both down for #196.
- Step 2: **Running**. The released app trusts the installed service.
- Step 3: the first line is denied (`Access to the path is denied`), the second says `True`, and the app says **Running**.
- Step 4: `LOCAL SERVICE` is denied. A time-out or `connected` isn't the expected result.

#148 also mentions what a false server could do with a client's identity. That isn't repeated here: the app and the browser program open the pipe with the same function, which has its own automated test.

### ST-15 The installer's guard as a standard user

Closes [#314](https://github.com/CornelioDev/keitora/issues/314), once it is done on both Windows 11 and Windows 10. 15 min, with a strict session of `KeitoraAdmin`.

1. Elevated: note the service's process id. **Switch user** to `KeitoraStd`.
2. In a **Command Prompt** opened normally, one at a time. If Windows asks for an administrator's password, choose **No**:

   ```bat
   msiexec /fomus C:\KeitoraTest\keitora-0.0.0-x64.msi
   msiexec /fomus C:\KeitoraTest\keitora-0.0.0-x64.msi SECONDSEQUENCE=1 REGISTRYSEARCHED=1
   msiexec /i C:\KeitoraTest\keitora-update.msi ALLUSERS=""
   ```

3. Back as `KeitoraAdmin`, run the last two in a **Command Prompt** opened with **Run as administrator**. If a message says that the service couldn't be stopped, choose **Cancel**, never **Ignore**.
4. Check the process id, the version and the session.

Expected: no command changes the process id, the version or the session, and `zq-blocked.exe` is still closed.

- The first command shows `A strict session is active`, or asks for an administrator's password.
- The second may ask for the password, or go on and fail by itself. Both are fine. In step 3 it fails and is undone.
- What the third shows can only be known here: capture it. **Close #314 only if Keitora refuses it by itself.** If the installer goes on, or offers **Ignore** for a service that it can't stop, the second point of #314 is confirmed, even if the session survived: leave the issue open.
- **It is a way out of a strict session only if the service stops or restarts, the version changes, or the session ends.** Then stop and [report it](#when-a-case-fails).

### ST-16 An install folder outside Program Files

Closes [#312](https://github.com/CornelioDev/keitora/issues/312). 10 min, with no session.

1. Uninstall Keitora. **Switch user** to `KeitoraStd` and, in a normal **Command Prompt**, type an administrator's password when Windows asks:

   ```bat
   start /wait msiexec /i C:\KeitoraTest\keitora-0.0.0-x64.msi INSTALLFOLDER=C:\KeitoraTest\elsewhere\ /l*v %TEMP%\folder.log
   sc.exe qc Keitora
   findstr /i "INSTALLFOLDER" %TEMP%\folder.log
   ```

2. Uninstall, and do the same as `KeitoraAdmin`, also from a normal **Command Prompt**.

Expected: both times `BINARY_PATH_NAME` is in `C:\Program Files\Keitora`, and `C:\KeitoraTest\elsewhere` doesn't exist. If the folder was used for either account, the issue is confirmed: keep the log's lines, and which account it was. If it wasn't, say in the closing comment that an administrator can still choose the folder from an elevated prompt, which this case doesn't try and [ADR-0035](adr/0035-msi-with-wix-and-the-service-s-own-custom-actions.md) should then list as a known limitation.

### ST-17 Brave starts the installed program, and policies go away with Keitora

Closes [#272](https://github.com/CornelioDev/keitora/issues/272). 20 min.

1. Normal: `reg query HKCU\SOFTWARE\Google\Chrome\NativeMessagingHosts` must find nothing, or nothing of Keitora.
2. Start a session that isn't strict with `Strict test`. Close Brave completely, open it again, and leave it open for a minute. Open `brave://policy` and `https://example.com`.
3. With only Brave open: `Get-Process keitora-nmh | Select-Object Path`, and look at **Settings** → **Browser extension**.
4. Do [SM-40](strict-mode-tests.md#sm-40-uninstall-during-a-strict-session) steps 3 and 4 with that session.

Expected: `NativeMessagingUserLevelHosts` is `0` in `brave://policy`; Brave stays open, says **Extension active** and shows Keitora's page; the program is `C:\Program Files\Keitora\keitora-nmh.exe`. Step 4 is as in SM-40. If Brave is closed after about 15 seconds, it doesn't read Chrome's key: write it in the issue.

### ST-18 A data folder left by a program of the user

Closes [#190](https://github.com/CornelioDev/keitora/issues/190). 10 min, from `files`.

1. Normal, to leave what a console run used to leave:

   ```powershell
   New-Item -ItemType Directory C:\ProgramData\Keitora | Out-Null
   Set-Content C:\ProgramData\Keitora\keitora.db 'old'
   (Get-Acl C:\ProgramData\Keitora).Owner
   ```

2. Install `C:\KeitoraTest\keitora-0.0.0-x64.msi` and open the app.
3. Elevated: `dir C:\ProgramData\Keitora*`, the data folder's `icacls`, and Keitora's last message.
4. Create a blocklist with an app, start a session, and open the app.

Expected: the owner in step 1 is `KeitoraAdmin` (if it is `Administrators`, the PowerShell was elevated: start again). After step 2 there is `Keitora.moved-` followed by 16 letters and numbers, with the old file in it, and a new, secured `Keitora`. The message names both folders. The session blocks.

### ST-19 Chrome's "no extensions on this site"

Closes [#261](https://github.com/CornelioDev/keitora/issues/261). 10 min.

1. In Chrome, open `chrome://extensions/sitePermissions`. If there is no such page, open `chrome://flags`, search for `extensions menu access control`, turn it on, restart Chrome and try again.
2. Add `example.com` to the sites where extensions aren't allowed. The names of these options change with Chrome's version: write down the version and what you see.
3. Open `https://example.com` and the extensions menu (the puzzle piece). It must say that extensions aren't allowed on this site; if it doesn't, the case proves nothing.
4. Start a session that isn't strict with `Strict test`, open `https://example.com` in Chrome and wait a minute.

Expected: Chrome shows Keitora's page, or is closed after about 15 seconds. It fails if the site opens and Chrome stays open. If this Chrome has no such option, write that and the version in the issue: nobody can use it yet.

### ST-20 Browser profiles

For [#274](https://github.com/CornelioDev/keitora/issues/274), which is already accepted for betas and stays open. 15 min.

1. During a session with `Strict test`, do [SM-35](strict-mode-tests.md#sm-35-a-new-browser-profile) steps 1 and 2 in Edge, Chrome and Brave, each already open before the session.
2. Stop the session, wait a minute and add a profile in each.

Expected: no profile can be added during the session, and one can be added after it. Write down whether `--profile-directory=zq-new` opens a new profile.

## D. Recovery steps

1 h 20 min. Go back to `installed` before each case. Do exactly what the guide says, even if you know a shorter way: the guide is what is being tested.

### ST-21 An administrator opened the data folder

Proves that **Continue** in File Explorer doesn't lose the history ([ADR-0038](adr/0038-judge-a-found-data-folder-and-report-refusals-in-the-event-log.md)). 15 min.

1. Open `C:\ProgramData\Keitora` in File Explorer and choose **Continue**. Close it. Elevated: `icacls C:\ProgramData\Keitora`.
2. **Without restarting**, update with `C:\KeitoraTest\keitora-update.msi`. Open the app and run `icacls` again.
3. Uninstall Keitora, do step 1 again, install `keitora-update.msi` again, and look at the same.

Expected: after step 1, `KeitoraAdmin` is on the list. After steps 2 and 3, blocklists and history are there, the data folder is secured, and there is no `C:\ProgramData\Keitora.moved-*`.

### ST-22 A standard user opened the data folder

Proves that the folder is set aside with its data, and that the guide's steps bring it back. 20 min.

1. As `KeitoraStd`, open `C:\ProgramData\Keitora` in File Explorer, choose **Continue** and type an administrator's password. As `KeitoraAdmin`, elevated: `icacls C:\ProgramData\Keitora`.
2. **Without restarting**, update with `keitora-update.msi` and open the app.
3. Follow [The app is empty after an update](user-guide.md#the-app-is-empty-after-an-update), with the commands of the message, in a **Command Prompt** opened with **Run as administrator**.
4. Go back to `installed`, repeat steps 1 and 2, and follow the guide in an elevated PowerShell.

Expected: after step 1, `KeitoraStd` is on the list. After step 2 the app is empty, and Event Viewer has the message, with the folder's new name and four commands like the guide's. After steps 3 and 4 the blocklists and the history are back.

### ST-23 Damaged data during a strict session

Proves the guide's [My data is damaged](user-guide.md#my-data-is-damaged). 15 min, with a strict session.

1. Take the service down. Elevated: `Set-Content C:\ProgramData\Keitora\keitora.db 'damaged'`. Bring the service back.
2. Quit Keitora from its tray icon and open it again. Try to uninstall it.
3. Follow the guide from [The app says "Service not connected"](user-guide.md#the-app-says-service-not-connected), until you reach the commands and have run them.

Expected: in step 2 the app says **Service not connected**, and uninstalling is refused with `A strict session is active`. The guide leads you to the right section, with no message in Event Viewer. After its commands the app works, with no blocklists; the old data is in `C:\ProgramData\Keitora.damaged`; and a new blocklist and session block. If `net stop` was refused the first time, write down how long it took.

### ST-24 The service's program is gone

Proves the guide's [antivirus](user-guide.md#my-antivirus-removed-or-blocked-keitora) and [refused uninstall](user-guide.md#uninstalling-is-refused-but-keitora-doesnt-work) sections. 20 min, with a strict session.

1. Take the service down. Elevated, as an antivirus would: `Move-Item 'C:\Program Files\Keitora\keitora-service.exe' C:\KeitoraTest\`. Then `Set-Service Keitora -StartupType Automatic`, and restart.
2. Follow [The app says "Service not connected"](user-guide.md#the-app-says-service-not-connected) until it sends you to the antivirus section.
3. Restore the file, elevated: `Move-Item C:\KeitoraTest\keitora-service.exe 'C:\Program Files\Keitora\'`. Restart, as the guide says.
4. Do step 1 again. This time follow the guide as if the file were still missing: try to uninstall, remove the mark, uninstall, and install `keitora-0.0.0-x64.msi` again.

Expected: in step 2 the service isn't running and doesn't start. After step 3 the strict session goes on, with the time it had. In step 4 uninstalling is refused first, and works after the `reg delete`, without the program. After installing, the data is there and the strict session goes on.

### ST-25 What the guide says about browsers

Proves [My browser closes by itself](user-guide.md#my-browser-closes-by-itself) and ["Managed by your organization"](user-guide.md#my-browser-says-managed-by-your-organization). Optional, 10 min, in Edge.

1. With no session, set the extension's **Site access** to **On click**, and look at **Settings** → **Browser extension**. Then turn the extension off and look again.
2. Start a session that isn't strict with `Strict test`, and wait 30 seconds. Stop the session and fix the extension with the guide.
3. Start another session, open Edge's menu, stop the session and look at the menu again after a minute.

Expected: **No site access**, then **Extension inactive**, within a few seconds or, at worst, a minute and a half. Edge is closed after about 15 seconds, and stays open once fixed. The "Managed by your organization" text is there only during the session.

## E. Long, rare or optional

Go back to `installed` before each case.

### ST-26 A first installation that fails

Proves that a failed installation leaves no browser policies (#309). 40 min. An open session comes back because uninstalling keeps the data.

1. Start a session that isn't strict with `Strict test`, and uninstall Keitora. Open `C:\KeitoraTest\keitora-fail.msi`. A black window may appear for 30 seconds: leave it. Accept the error.
2. Elevated: `Get-Service Keitora`, `reg query HKLM\SOFTWARE\Keitora`, `reg query HKLM\SOFTWARE\Policies\Microsoft\Edge`.
3. Install `keitora-0.0.0-x64.msi`, stop the session and start a strict one. Take the service down, run `reg delete HKLM\SOFTWARE\Keitora /v StrictSessionActive /f`, uninstall, and open `keitora-fail.msi` again.
4. Repeat the commands of step 2, and start `zq-blocked.exe`. Repeat them once the session's time is over, and then after a restart.

Expected: in step 2 there is no service, no key, and none of the session's [policies](adr/0030-browser-policies-held-during-website-sessions.md). In step 4 the service still runs although the installation failed: `StrictSessionActive` and the policies are there, and the app is closed. A few seconds after the session ends, both are gone. After the restart there is no service.

### ST-27 An update that fails

Proves that the old version comes back. 15 min.

1. Start a session that isn't strict with `Strict test`. Open `C:\KeitoraTest\keitora-fail.msi` and accept the error after half a minute.
2. Check the version, the service, `edge://policy` and the app.

Expected: one entry, 0.0.0; the service is `Running`; the session, the blocklists and the history are there, and the site is still blocked.

### ST-28 A strict session that starts while the uninstaller waits

[SM-40](strict-mode-tests.md#sm-40-uninstall-during-a-strict-session) step 2. 15 min. It depends on Windows showing a dialog that waits; if it doesn't, write that.

### ST-29 An older version

Proves that going back is refused. 5 min.

1. Update with `keitora-update.msi`, then open `keitora-0.0.0-x64.msi`.

Expected: `A newer version of Keitora is installed.`, followed by the same in Spanish, and nothing changes.

### ST-30 Sleep and hibernation

[SM-19](strict-mode-tests.md#sm-19-sleep-until-the-session-is-over) and [SM-20](strict-mode-tests.md#sm-20-hibernate-until-the-session-is-over). 30 min. **Skip it in a virtual machine**, which may have neither, and run it on a spare laptop when there is one, never your daily one. There, also choose **Shut down** during a strict session, wait five minutes and turn it on again, with Windows' **Fast Startup** on: it isn't the same as a restart, and the session must go on, still strict.

### ST-31 A PC joined to a domain or to Entra ID

Proves that the installer recognizes the administrators there. Only if there is such a test PC, never one in daily use. 30 min.

1. Do ST-21, signed in with an administrator's account of the organization.
2. Do it again with the network disconnected.

Expected: as in ST-21. An account that is an administrator only through a group, such as Domain Admins, is a known exception: its folder is set aside, as in ST-22.

### ST-32 The rest of strict-mode-tests.md

Every `SM-xx` that no case above uses. About half a day. Its [table of sessions](strict-mode-tests.md#which-cases-share-a-session) says which ones go together.

## When a case fails

1. **Don't restart or go back yet.** Capture the screen, and note the time and the last step you did.
2. Copy the folder `C:\ProgramData\Keitora\logs` (elevated: `Copy-Item C:\ProgramData\Keitora\logs C:\KeitoraTest\logs -Recurse`; don't open it in File Explorer) and Keitora's last message in Event Viewer. The logs hold no blocklists.
3. If the installer failed, repeat it, elevated, with a log: `msiexec /i <the MSI> /l*v C:\KeitoraTest\install.log`. That log and the captures can show account names and folders: take out anything private before you paste them.
4. On a virtual machine, shut down and take a snapshot named after the case, such as `fail-ST-06`.
5. Report it:
   - Something doesn't work, or the guide is wrong: [a bug](https://github.com/CornelioDev/keitora/issues/new?template=bug_report.yml).
   - A way out of a strict session: [a strict mode bypass](https://github.com/CornelioDev/keitora/issues/new?template=strict_mode_bypass.yml).
   - Somebody who isn't an administrator gets an administrator's power: [privately](https://github.com/CornelioDev/keitora/security/advisories/new), never in a public issue.
6. Go on, or stop:
   - **ST-02 to ST-04:** stop, as nothing else can be trusted, unless only an icon is wrong.
   - **Any other case of the minimum:** go on, from the case's snapshot if there is one, to find everything in one round. The beta waits for the fix, and then ST-02 to ST-04, the failed case and the cases it touches are repeated with new files.
   - **Any other case:** write it down and go on. The maintainer decides whether the beta waits.

## Results

Paste this in the issue, once per Windows version. The result is `pass`, `fail` or `skipped`, with what you saw when it isn't `pass`, and in the cases that ask you to write something down.

```markdown
**Files:** run <number> (0.0.0) · **Windows:** <winver> · **Smart App Control:** <on, off or evaluation>
**Browsers:** Edge <version>, Chrome <version>, Brave <version> · **Date:** <date> · **By:** <name>

| Case                                         | Result | Notes |
| -------------------------------------------- | ------ | ----- |
| ST-01 Files                                  |        |       |
| ST-02 Install                                |        |       |
| ST-03 Extension                              |        |       |
| ST-04 First session                          |        |       |
| ST-05 Same installer, reinstall              |        |       |
| ST-06 Update                                 |        |       |
| ST-07 Uninstall                              |        |       |
| ST-08 App and service                        |        |       |
| ST-09 Uninstall and update refused           |        |       |
| ST-10 Task Manager                           |        |       |
| ST-11 Restart (#176, #188)                   |        |       |
| ST-12 Clock                                  |        |       |
| ST-33 Browser ways out                       |        |       |
| ST-13 Safe Mode (#297)                       |        |       |
| ST-14 Pipe (#148, #196)                      |        |       |
| ST-15 Guard, standard user (#314)            |        |       |
| ST-16 Install folder (#312)                  |        |       |
| ST-17 Brave, policies (#272)                 |        |       |
| ST-18 User's data folder (#190)              |        |       |
| ST-19 Chrome, site without extensions (#261) |        |       |
| ST-20 Profiles (#274)                        |        |       |
| ST-21 Folder opened by an administrator      |        |       |
| ST-22 Folder opened by a standard user       |        |       |
| ST-23 Damaged data                           |        |       |
| ST-24 Service program gone                   |        |       |
| ST-25 Browser messages                       |        |       |
| ST-26 Failed installation                    |        |       |
| ST-27 Failed update                          |        |       |
| ST-28 Session while uninstalling             |        |       |
| ST-29 Older version                          |        |       |
| ST-30 Sleep, hibernation                     |        |       |
| ST-31 Domain or Entra ID                     |        |       |
| ST-32 Rest of strict-mode-tests.md           |        |       |
```
