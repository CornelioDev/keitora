# 0041 — Play the alarm from Rust with `PlaySoundW`, with sounds that a script makes

- **Status:** Accepted
- **Date:** 2026-12-30

## Context

Until T-6.15, the only sound at the end of a phase was that of the Windows notification, on or off. Windows doesn't play it when it doesn't show the notification, as with Do not disturb on, and it sounds like any other app's.

T-6.15 asks for an alarm of Keitora's own, chosen among several and played on request in Settings. It must sound with the window hidden in the tray, whether or not Windows shows the notification, and its license must let us ship it.

## Decision

- **Rust plays the alarm.** The event subscription, which already shows the notifications, plays it when a phase or a completed session ends. It asks for it before it shows the notification, which is now always silent.
- **With `PlaySoundW`**, wrapped by `keitora_sys::sound::play`: from memory, without waiting for the end, and never with Windows' default sound instead. A new sound replaces the one playing. One that can't be played, such as with no audio device, is dropped without an error.
- **The file's sizes are checked first.** `PlaySoundW` takes no length: it trusts the sizes written in the file and would read past its end. `play` refuses anything but a complete PCM WAV file, and takes a `&'static [u8]` because Windows goes on reading it after the call.
- **The interface sends only a name**: `none`, `alarm_clock`, `alarm_clock_double`, `alarm_clock_soft`, `chime`, `bell`, `marimba` or `digital`, in `set_notification_texts` and in the new local command `play_alarm`. The capability and the Content Security Policy don't change.
- **A script makes the sounds.** `scripts/build-sounds.mjs` computes them from sine waves, so they are original work under the project's license. The WAV files are committed and built into the program, and a test fails if they aren't the ones the script makes.
- **The default is `alarm_clock`**, the ring of a classic alarm clock. The maintainer chose it by ear, along with the other two clocks.
- **The choice is stored as `keitora.alarm`** in the webview ([ADR-0024](0024-desktop-preferences-in-local-storage.md)). Whoever had turned the old switch off keeps no sound.

## Alternatives considered

- **Audio in the webview**: no Win32 call, but it needs `media-src` in the Content Security Policy, and a hidden webview can be throttled or suspended, which is when the alarm matters most.
- **The notification's own sound**: it depends on Windows showing the notification. It also takes only Windows' sounds, or a file of a packaged app, which Keitora isn't.
- **A Rust audio crate, such as `rodio`**: volume and more formats, for many more dependencies. One call is enough for a short WAV file.
- **Sounds from a free library**: each brings a license and an author to check, credit and keep track of.

## Consequences

- The alarm sounds even with Do not disturb on. **None** turns it off, and Windows' volume mixer has Keitora's volume.
- The seven files add about 670 KB to the app.
- `keitora-service.exe` and `keitora-nmh.exe` also link `keitora-sys`, but don't import `winmm.dll`: the linker leaves out a function that nothing calls. Checked in their import tables, in debug and release builds.
- A new alarm needs notes in the script, a variant of `Alarm`, and its name in the interface, in both languages.
