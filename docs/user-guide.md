# Keitora user guide

Keitora is a Pomodoro timer for Windows that blocks the websites and apps you choose while you focus. This guide covers installing the beta, your first session, updating, uninstalling, and what to do when something goes wrong.

> **Nothing is published yet.** This guide is ready for the first beta, which will appear on the [Releases page](https://github.com/CornelioDev/keitora/releases). A beta is a test version: expect some rough edges.

- [Before you start](#before-you-start)
- [Download and check](#download-and-check)
- [Install](#install)
- [Add the extension to your browsers](#add-the-extension-to-your-browsers)
- [Your first session](#your-first-session)
- [Strict sessions](#strict-sessions)
- [Update](#update)
- [Uninstall](#uninstall)
- [If something goes wrong](#if-something-goes-wrong)
- [Privacy](#privacy)
- [Report a problem](#report-a-problem)

The app is in English or Spanish, following the language of Windows. You can change it in **Settings** → **Language**. This guide uses the English names.

## Before you start

You need:

- **Windows 11, or Windows 10 with its updates installed (version 22H2)**, 64-bit, on a PC with an Intel or AMD processor. The installer doesn't check your version of Windows, and we don't test Keitora on older ones or on ARM PCs.
- **An administrator's permission**, to install, update and uninstall. You don't need it to use Keitora.
- **Chrome, Edge or Brave**, if you want to block websites. Keitora closes the other browsers it knows during a session that blocks a website.

**The beta is meant for PCs that one person uses.** If several people have an account on yours:

- They all share the same blocklists, history and session. Anyone signed in can see them, change the blocklists, and stop a session that isn't strict. Anyone can also start a strict one, which nobody can then stop.
- Apps and browsers are closed only for the account that started the session.
- Keitora doesn't tell accounts apart when it checks the extension. If someone else has the same browser open with the extension working, Keitora may say **Extension active** and leave yours open without it.
- While a session blocks a website, some browser features are turned off for every account: private and guest windows, adding a browser profile, and connections between the browser and programs installed for one user only. A password manager's extension may stop talking to its desktop app until the session ends.

## Download and check

From **the same release** on the [Releases page](https://github.com/CornelioDev/keitora/releases), under **Assets**, download both files to your **Downloads** folder:

- `keitora-<version>-x64.msi`, the installer
- `keitora-extension-<version>.zip`, the browser extension

Your browser may warn that the installer isn't commonly downloaded. Keep the file, but don't open it yet.

### Check that the files are really ours

Windows can't tell you who made this beta, and Keitora's installer gets full access to your PC, so check the files first. You need a free [GitHub](https://github.com/signup) account.

1. Open the **Start** menu, type `PowerShell` and open **Windows PowerShell**.
2. Install GitHub's own checking tool. Paste this line and press Enter:

   ```powershell
   winget install --id GitHub.cli --exact
   ```

   If it asks you to accept its terms, type `Y` and press Enter. If Windows doesn't know `winget`, download the tool from [cli.github.com](https://cli.github.com) instead.

3. Close PowerShell, open it again, and sign in to GitHub. It shows a code and opens your browser, where you type it. If it asks something else, press Enter to accept its suggestion.

   ```powershell
   gh auth login --hostname github.com --git-protocol https --web
   ```

4. Paste these lines, with the version you downloaded in the second one:

   ```powershell
   cd "$HOME\Downloads"
   $version = "0.1.0-beta.1"
   $from = "--repo", "CornelioDev/keitora", "--signer-workflow", "CornelioDev/keitora/.github/workflows/release.yml", "--source-ref", "refs/tags/v$version", "--deny-self-hosted-runners"
   gh attestation verify "keitora-$version-x64.msi" $from
   gh attestation verify "keitora-extension-$version.zip" $from
   ```

**Each file must show `Verification succeeded!`** If the message is about signing in, the connection, or a file that isn't in your **Downloads** folder, fix that and try again. For anything else, **don't install it**: delete the files and [tell us](#report-a-problem). In particular, `HTTP 404: Not Found` isn't a connection problem: it means that GitHub has no proof of where that file comes from.

You can sign the tool out afterwards with `gh auth logout`.

**What this proves:** the file was built by Keitora's release process, from the public code of that version, and hasn't changed since. **What it doesn't prove:** that the program has no bugs or security holes.

**The "Immutable" badge isn't enough.** That badge, and the "release attestation" GitHub adds to a release, only say that the files haven't changed since they were published. They don't say how the files were made, so they don't replace this check.

## Install

1. Double-click `keitora-<version>-x64.msi`.
2. Windows may show **Windows protected your PC**. Choose **More info**, then **Run anyway**.
3. Windows asks whether to allow an app from an **unknown publisher** to make changes. Choose **Yes**, or type an administrator's password.
4. A small window shows the progress and closes by itself. There is nothing to choose.
5. Open **Keitora** from the **Start** menu. In **Settings**, **Blocking service** should say **Running**.

**Why the warnings?** The beta isn't signed: it doesn't carry the certificate that tells Windows who made a program. Windows shows the same warnings for a harmless program and a harmful one, which is why the check above matters. Signing comes after the first beta.

- **Smart App Control blocked it.** This Windows 11 feature can block programs that aren't signed, with no exception for a single app. Wait for a signed version. We don't recommend turning Smart App Control off, as that lowers the protection of your whole PC.
- **It asks for the Microsoft Edge WebView2 Runtime.** Install it from [Microsoft](https://go.microsoft.com/fwlink/p/?LinkId=2124703) and open the installer again.
- **It fails for another reason.** See [The installation fails](#the-installation-fails).

## Add the extension to your browsers

The extension is what blocks websites. It isn't in the browsers' stores yet, so you load it by hand.

1. Right-click `keitora-extension-<version>.zip` and choose **Extract All**. Pick a folder that you will keep, such as `C:\Users\<your name>\Keitora`. You get a folder named `keitora-extension` in it. **Don't move or delete that folder**: the browser uses the extension from there.
2. In your browser, type this in the address bar:

   | Browser | Address |
   |---|---|
   | Chrome | `chrome://extensions` |
   | Edge | `edge://extensions` |
   | Brave | `brave://extensions` |

3. Turn on **Developer mode**, and leave it on.
4. Choose **Load unpacked** and select the `keitora-extension` folder, the one with the file `manifest.json` in it.
5. Keitora appears in the list. Its ID must be `mpjceoegilmbcicafjmmpcoohglmdpkb`. With any other, Keitora can't talk to it: extract the zip again and load that folder.
6. In the Keitora app, **Settings** → **Browser extension** should say **Extension active** for that browser while it is open.

**Do this in every browser you use, and in every profile of each browser.** A profile is what you switch to with the picture at the top right of the browser. In a profile without the extension, websites aren't blocked, and Keitora can't always notice.

If your browser suggests turning off extensions in developer mode, keep Keitora's on.

### What happens to each browser

This applies while a session is blocking at least one website:

| Browser | What Keitora does |
|---|---|
| Chrome, Edge and Brave with the extension | Shows a Keitora page instead of the blocked sites |
| Chrome, Edge and Brave without it, or with it turned off | Closes the browser after about 15 seconds, each time you open it |
| Firefox, Opera, Vivaldi, Arc and other browsers on Keitora's list | Closes them at once |
| A browser that Keitora doesn't know | Nothing: it isn't closed, and its sites aren't blocked |

New private and guest windows are turned off too, from the start of such a session to its end, breaks included. **Close your private windows before you start**: one that is already open may stay open, and the extension doesn't run in it.

If a session blocks only apps, Keitora leaves your browsers alone, unless one of them is on the list.

## Your first session

**Save your work first.** Keitora closes a blocked app at once, and the app doesn't get to ask whether to save. If a session would close apps that are open, Keitora names them before it starts, and you can cancel. Don't count on it alone: if Keitora can't tell which apps are open, the session starts without the warning.

1. In **Blocklists**, choose **New list**, give it a name and choose **Create list**.
2. In **Sites**, type a site and choose **Add**. `youtube.com` blocks all of YouTube, and `youtube.com/shorts` only that part. Leave out `https://` and `www.`: `www.youtube.com` blocks only `www.youtube.com` and `youtube.com`, not `m.youtube.com`.
3. In **Apps**, choose **Add application**, select the apps and choose **Add**. If one isn't listed, use **Browse for .exe…**.
4. If you need part of a blocked site, add it in **Exceptions**, such as `music.youtube.com`.
5. In **Timer**, choose your **Blocklist** and a **Preset**. **Classic** is 25 minutes of focus and 5 of break, four times, with a last break of 15: a little over two hours. For a shorter try, set your own times in **Settings** → **Timer**, choose **Save**, and pick **Your default**.
6. Leave **Strict mode** off this time, and choose **Start focus**.

Now open a site and an app from your list. The site shows a page saying that it is blocked, and the app closes. In a session that isn't strict, you can use **Pause**, **Stop** and, in a break, **Skip break** whenever you like.

Good to know:

- Breaks unblock everything, unless you turn on **Keep blocking during breaks** in the blocklist.
- When the session ends, or a break unblocks the site, a tab that shows the blocked page goes back by itself to the page it was on. It opens the site's home page instead if the extension no longer remembers that page, as when the browser was restarted or a link from another site redirected there.
- The extension's icon shows the minutes left, and choosing it shows the phase, the cycle and the time. In Chrome, Edge and Brave, the icon may be inside the **Extensions** menu (a puzzle piece), where you can pin it to the toolbar. You pause or stop the session in the app.
- To block the site you are on, choose the extension's icon, pick a blocklist and choose **Add**. It covers the whole site, and applies at once if a session with that list is running. If it can't be added, Keitora says why: for example, no blocklist can be changed during a strict session. To remove a site, use **Blocklists** in the app.
- Closing the window doesn't end the session. Keitora stays next to the clock, in the notification area. **Quit Keitora**, in that icon's menu, closes the app, and the session and the blocking still go on.
- Time with the PC off or asleep normally doesn't count, so the session ends later.
- **Blocked attempts** counts the apps and browsers that Keitora closed. Visits to blocked websites aren't counted yet.

## Strict sessions

**Read this before you start one.** A strict session is a promise that you can't take back until the timer ends, last break included. Until then:

- You can't pause it, stop it, skip a break or make it shorter.
- You can't change any blocklist.
- You can't uninstall, repair or update Keitora.
- Closing the app or restarting the PC doesn't end it: it goes on where it was.
- We can't end it for you: there is no code to unlock it.

So, before you start one:

- Try the same blocklist in a normal session first.
- Check that it doesn't block anything you may need, such as your work, your calls or your bank.
- Check the length. With several cycles, it can be hours.

To start one, turn on **Strict mode** in **Timer** and choose **Start focus**. Read the summary, which names the open apps it would close, tick **I understand I won't be able to stop it early.** and choose **Start strict session**.

For a little more help against the temptation, **Settings** → **Block Task Manager in strict sessions** also closes Task Manager and similar tools. It applies from the next strict session.

### What strict mode can't do

**An administrator of the PC can always get around it.** Windows gives administrators the last word over every program, and no app can change that. Keitora only tries to make giving up harder than waiting. If you want it to hold better, use a standard Windows account every day and keep the administrator's password out of reach.

Other things it doesn't cover:

- Another device, a virtual machine, or a program run with another Windows account.
- An app that was renamed, or a website opened inside a program that isn't a browser.
- A blocked website reached another way: by its IP address, through a proxy, a translation or an archive site, or, in some cases, shown inside another page.
- A browser that Keitora doesn't know, or a browser profile without the extension.
- Someone who changes the extension's files, or removes its rules with the browser's developer tools.

## Update

Keitora can check for new versions. The app asks once whether it may; if you choose **Yes, check**, it asks GitHub when it starts and once a day (sooner if a check fails, for example with no network yet), and tells you when there is a newer version. **Open releases page** shows it in your browser, and **Dismiss** hides the notice until an even newer one comes out. Keitora never downloads or installs anything: you update as below, both the app and the extension. You can turn the check on or off in **Settings** → **Check for new versions**.

If you'd rather not, you can also choose **Watch** → **Custom** → **Releases** on [Keitora's GitHub page](https://github.com/CornelioDev/keitora).

You can't update during a strict session: the installer says **A strict session is active**. Wait until it ends.

1. End your session. [Download and check](#download-and-check) both files of the new version.
2. Choose **Quit Keitora** in the menu of its icon next to the clock, and close your browsers.
3. Open the new installer, as in [Install](#install). If Windows asks you to restart, do it.
4. Delete the old `keitora-extension` folder and extract the new zip to the same place, so that the new folder has the same name.
5. In every browser and profile, open the extensions page and choose **Reload** (a round arrow in Chrome) on Keitora. If it isn't in the list, [load it again](#add-the-extension-to-your-browsers).

Your blocklists, settings and history are kept. If the app is empty after an update, [your data is still there](#the-app-is-empty-after-an-update).

Don't go back to an older version: it may not be able to read your data.

## Uninstall

You can't uninstall during a strict session. Wait until it ends.

1. End your session. In Keitora, turn off **Settings** → **Start with Windows** if you had it on.
2. **Remove the extension by hand**, in every browser and profile: open the extensions page and choose **Remove** on Keitora. Uninstalling doesn't do it, and a leftover extension could keep blocking sites if a session was running. Then you can delete the `keitora-extension` folder.
3. Choose **Quit Keitora** in the menu of its icon next to the clock, and close your browsers.
4. In Windows, open **Settings** → **Apps** → **Installed apps** (**Apps & features** in Windows 10), find **Keitora** and choose **Uninstall**.

Uninstalling removes the programs and puts back the browser settings that Keitora changed. This stays on your PC:

- **Your blocklists, settings, history and logs**, in `C:\ProgramData\Keitora`. If you install Keitora again, it finds them, and a session that hadn't ended goes on. To delete them for good, once Keitora is uninstalled, open PowerShell with **Run as administrator** and run:

  ```powershell
  Remove-Item -Recurse "$env:ProgramData\Keitora"
  ```

- **The app's own preferences**, such as its language and theme, in a folder that you can delete too. To find it, paste `%LOCALAPPDATA%\io.github.corneliodev.keitora` in File Explorer's address bar.
- In rare cases, folders in `C:\ProgramData` with old data: `Keitora.damaged`, if you [set it aside](#my-data-is-damaged), or a name that starts with `Keitora.moved-`, if [the installer did](#the-app-is-empty-after-an-update). Don't use the command above on a `Keitora.moved-` folder: someone else may have put links in it that lead to other files.

## If something goes wrong

Some of these steps need a terminal with administrator rights: open the **Start** menu, type `PowerShell`, right-click **Windows PowerShell** and choose **Run as administrator**.

Don't open `C:\ProgramData\Keitora` in File Explorer. Its **Continue** button changes who can use that folder, which can make Keitora stop trusting your data.

### My browser closes by itself

A session is blocking a website, and Keitora doesn't see the extension working in that browser. If you need the browser to fix it, stop the session or wait for a break or its end. Then look at **Settings** → **Browser extension**:

- **Extension inactive:** open that browser, check that the extension is there and turned on in every profile, and choose **Reload**. If it isn't there, [load it again](#add-the-extension-to-your-browsers).
- **No site access:** on the extensions page, choose **Details** on Keitora and set its site access to **On all sites**.

### My browser says "Managed by your organization"

That's normal during a session that blocks a website. Keitora turns off private windows with the same settings that companies use. On a PC of your own, it doesn't mean that anybody else is managing your browser. Keitora puts those settings back when the session ends.

### The app says "Service not connected"

The service is the part of Keitora that blocks, and it runs in the background. While it doesn't work, apps aren't closed, sites may stay blocked, and the time of a session doesn't run. The app can take a while to notice that the service stopped or came back: choose **Quit Keitora** in the menu of its icon next to the clock, and open it again, to see how it really is.

1. Restart the PC, wait a minute and open Keitora again.
2. If it goes on, see whether [Keitora left a message](#keitoras-messages-in-event-viewer). If it says that the service won't use the folder `C:\ProgramData\Keitora`, set that folder aside with the commands in [My data is damaged](#my-data-is-damaged). If it names the `logs` folder inside it, your data isn't the problem: [report it](#report-a-problem) before you set anything aside.
3. If there is no message, open **Services** from the **Start** menu and look for **Keitora**:
   - If it isn't **Running** and won't start, [your antivirus](#my-antivirus-removed-or-blocked-keitora) may have taken its program away.
   - If it is **Running**, [your data may be damaged](#my-data-is-damaged).

### Keitora's messages in Event Viewer

When Keitora can't show a problem in the app, it leaves a message in Windows. Open **Event Viewer** from the **Start** menu, then **Windows Logs** → **Application**, and look for an error with the source **Keitora**. Windows first says that it can't find a description, and Keitora's own text comes after that.

**Don't run a command just because a message there says so.** Any program on your PC can leave a message that claims to be from Keitora. Use them to learn what happened, and run only the commands in this guide.

### My antivirus removed or blocked Keitora

Antivirus programs are wary of new, unsigned programs, and Keitora closes other programs, which can look suspicious. Without its service, Keitora doesn't block. Repairing or uninstalling may fail as well, as the installer has a copy of the same program inside.

1. [Check the installer](#check-that-the-files-are-really-ours) that you used. If the check fails, let the antivirus remove Keitora, and tell us. The check covers the installer, not the file that the antivirus took away.
2. Find what was removed in your antivirus. In Windows Security, that is **Virus & threat protection** → **Protection history**. Go on only if the entry names exactly `C:\Program Files\Keitora\keitora-service.exe`. For any other file, leave it where it is.
3. If you decide to trust Keitora, restore that file. If it's taken away again, make an exception for **that one file**. Don't make one for a folder, and don't turn the antivirus off. In Windows Security, avoid **Allow on device**: it accepts the threat that was found, which may match other files too.
4. Restart the PC. If a strict session was active, it goes on.
5. If the file is still missing, uninstall Keitora and install it again from the installer you checked. Your data is kept. If a strict session is in the way, see [the next section](#uninstalling-is-refused-but-keitora-doesnt-work).

If the antivirus stops the uninstaller too, an exception for that file doesn't help, as the installer runs its own copy. Report the mistake to the maker of the antivirus, and wait for their fix.

Please [tell us](#report-a-problem) which antivirus it was.

### Uninstalling is refused, but Keitora doesn't work

The installer refuses while a strict session is active, and the session's time only runs while Keitora's service works. If the service can't start any more, the session never ends, and neither does the refusal. An administrator can remove the mark that the installer looks for.

**Only do this if Keitora is broken**, after trying the steps in [The app says "Service not connected"](#the-app-says-service-not-connected). It takes away one of the protections of strict mode, and it isn't meant for ending a session. In a terminal with administrator rights:

```powershell
reg delete HKLM\SOFTWARE\Keitora /v StrictSessionActive /f
```

Then uninstall Keitora as usual.

- If the command can't find the value, no strict session was holding it back, and the problem is another one.
- If Windows says that the Keitora service couldn't be stopped, **cancel, and never choose to ignore it**. Keitora is working after all. Restart the PC: if a strict session is active, that puts the mark back. Then wait for the session to end.

### My data is damaged

If Keitora can't read its data, for example after a disk error, it doesn't guess: it blocks no apps, shows no blocklists, and keeps trying. It never deletes the data. If that happened during a strict session, it can't know that the session is over, so it also refuses to be stopped, updated or uninstalled, with no end time.

Restart the PC first, as the problem may be temporary. If it isn't, and you got here through the steps in [The app says "Service not connected"](#the-app-says-service-not-connected), you can start again with empty data. **You lose your blocklists, settings and history**, and the session that was running, strict or not. In a terminal with administrator rights, run these one at a time:

```powershell
reg delete HKLM\SOFTWARE\Keitora /v StrictSessionActive /f
net stop Keitora
Rename-Item "$env:ProgramData\Keitora" "Keitora.damaged"
net start Keitora
```

- The first line may say that it can't find the value. That only means that no strict session was active.
- If the second says that the service isn't started, go on.
- If the second says that the service can't be stopped, wait a few seconds and try once more. If it's refused again, **don't go on**: Keitora is working, and a strict session may be active. Restart the PC, which puts its protection back, and wait for the session to end.

The old data stays in `C:\ProgramData\Keitora.damaged`. Please [report it](#report-a-problem), but don't attach that folder: it holds your blocklists and history.

### The app is empty after an update

Your data is most likely still there. The installer only uses a data folder that nobody but administrators could have changed. Otherwise it moves the folder aside, with everything in it, and starts a new one.

This can happen if someone opened `C:\ProgramData\Keitora` in File Explorer and chose **Continue**, for example with an administrator's password typed in a standard account: Windows then gives that account access to the folder.

To bring the data back:

1. Keitora must be installed. If the installation itself failed, install it first.
2. Look for [Keitora's message](#keitoras-messages-in-event-viewer) from the moment of the update. It says why the folder was moved, and its new name.
3. If the message has steps to bring the data back, compare them with these. The real ones have only these four commands, and only the letters and numbers after `moved-` change:

   ```powershell
   net stop Keitora
   del "C:\ProgramData\Keitora\keitora.db*"
   robocopy "C:\ProgramData\Keitora.moved-0123456789abcdef" "C:\ProgramData\Keitora" keitora.db keitora.db-journal /XJ /R:0
   net start Keitora
   ```

   **If anything else is different, don't run them**, and [tell us](#report-a-problem).
4. Run the ones in the message, with its folder name, not the example above. Run them one at a time in a terminal with administrator rights, only if the app has been empty since that update and nobody else could have put that folder there. They replace what Keitora has recorded since. If the first one fails, stop: a strict session may be active. If the third one reports a failed file, repeat the second and the third before the last.

If the message has no steps, the folder isn't safe to bring back.

### The installation fails

If the installer says that a program it needs didn't finish as expected, close your other programs, restart the PC and try again. If it goes on, [Keitora's message](#keitoras-messages-in-event-viewer) may say why. An antivirus [can also be the cause](#my-antivirus-removed-or-blocked-keitora).

## Privacy

Keitora has no accounts, no ads and no usage statistics, and it sends nothing about you or your sessions. It only connects to the internet if you let it [check for new versions](#update), which is off until you say yes.

- With that check on, the app asks GitHub (`api.github.com`) for the list of Keitora's releases when it starts and once a day. As with any visit to a website, GitHub sees your IP address and details of the browser built into the app, such as its version and your language, and it can tell that the request comes from Keitora. No identifier, cookie, blocklist, history or other usage data is sent.

- Your blocklists, settings, session history and the apps that were blocked are in `C:\ProgramData\Keitora`. Only administrators can open that folder, but every account on the PC can see that data in the app.
- The extension asks for access to every website because it has to compare each address with your blocklist. It does that inside your browser, and doesn't record or send the pages you visit. When you add a site from its icon, only the site's name, such as `example.com`, goes to Keitora on your PC.
- The app's window uses Microsoft Edge WebView2, a part of Windows that many apps share. Microsoft may collect [diagnostic data about it](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy), which you control in Windows' own **Diagnostic data** setting.

## Report a problem

You need a free GitHub account. Reports are public, so leave out anything private.

- **Something doesn't work:** [report a bug](https://github.com/CornelioDev/keitora/issues/new?template=bug_report.yml). Give the full version, as in the name of the installer (`0.1.0-beta.1`), since Windows only shows `0.1.0`.
- **You found a way out of a strict session:** [report a strict mode bypass](https://github.com/CornelioDev/keitora/issues/new?template=strict_mode_bypass.yml). It isn't a secret, and it helps.
- **You found a security problem**, such as a way for another person or program to take control of the PC through Keitora: [report it privately](https://github.com/CornelioDev/keitora/security/advisories/new), never in a public issue. Do the same if a downloaded file fails the check.
- **You have a question:** ask in [Discussions](https://github.com/CornelioDev/keitora/discussions).
