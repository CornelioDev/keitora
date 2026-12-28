# 0033 — Optionally end Task Manager and the service tools during strict sessions

- **Status:** Accepted, extended by [ADR-0037](0037-refuse-stop-requests-and-run-in-safe-mode.md) (stop requests are refused)
- **Date:** 2026-12-23

## Context

A strict session can't be stopped through Keitora, and since T-5.2 a killed service is restarted by its recovery actions and restores the session. A user who regrets a strict session can still open Task Manager, the Services console or a command prompt and stop the service cleanly, which recovery doesn't undo. That takes an administrator, so it is out of the threat model's scope as a barrier, but on a machine whose daily account is an administrator it is a few clicks away. T-5.6 adds an optional deterrent that makes that impulse cost more, off by default because it also takes away tools a user may need for other reasons.

## Decision

- **A setting, off by default.** `block_system_tools: bool` joins the user's settings, read with `get_settings` and changed with `update_settings`, and stored with the other settings in the service's database. Settings stored before T-5.6 read it as false. The desktop app shows it as a switch in the Settings page's Blocking service card, sent at once; strict mode doesn't lock it.
- **Captured when a strict session starts.** A session with `UntilTimerEnds` reads the setting at its start and keeps that value for its whole life: it is saved in the session's snapshot (ADR-0011) as a top-level `block_system_tools: true` next to `session` and `blocklist_id`, written only when true, and restored with it (ADR-0019); a snapshot without it reads false, and one with anything but a boolean can't be read, so the engine doesn't start. A change of the setting during a session is accepted, like any settings change, and reaches only the next strict session, in either direction: turning it off can't lift it mid-session, and turning it on can't surprise a session already running. A strict start whose settings can't be read is refused rather than run without what the user asked for. Unlocked and `RandomText` sessions never capture it.
- **When.** While the published session is strict, captured the setting on and its schedule runs, focus and breaks alike, whatever its blocklist holds or its `block_during_breaks` says (`Enforcement::blocks_system_tools_at`); never once the schedule has run out, even before a tick records the end.
- **What: a fixed list, by file name.** `keitora_service::monitor::SYSTEM_TOOLS` is `Taskmgr.exe`, `mmc.exe` (which runs `services.msc`), `sc.exe`, `net.exe`, `net1.exe`, `taskkill.exe`, `msconfig.exe`, `resmon.exe` and, since T-6.9, `perfmon.exe`: `resmon.exe` exits at once and Resource Monitor goes on as `perfmon.exe /res`. The monitor ends the starter's processes whose image has one of those file names, in any folder and in any letter case, as it does unsupported browsers (ADR-0029), as soon as it sees them, with the owner, protected and PPL rules of app targets, and records each as a blocked app named as in the list. The list lives in the service: no client can change it, and it is never added to a blocklist.
- **Additive wire field.** On the wire the field is `settings.block_system_tools`, written only when true, so a frame with it off is byte for byte what it was before, and missing reads as false; `null` or any other non-boolean is `malformed`. The protocol version stays 1.
- **Development.** `KEITORA_DEV_SYSTEM_TOOL_EXE_PREFIX`, read only by debug builds under `--console` with the rules of `KEITORA_DEV_BROWSER_EXE_PREFIX`, makes the tools `<prefix>` + each name, so tests never end a real tool. The installed service and release builds ignore it.

## Alternatives considered

- **Read the setting live** instead of capturing it: turning it off would lift it in the middle of a strict session, the very moment it is meant for.
- **On by default**: it closes tools a user needs for unrelated work during every strict session; a deterrent this strong should be chosen.
- **Add the tools to the session's blocklist**: blocklists are the user's data and only apply during focus (unless `block_during_breaks`); the tools would show up in the editor, and a break would lift them.
- **Match by full path under `System32`**: a copy of `Taskmgr.exe` elsewhere would escape it. File names are consistent with the browsers (ADR-0028, ADR-0029) and also catch a copy that keeps its name.
- **Deny the tools with policy** (`DisableTaskMgr`, Software Restriction Policies): needs writing and restoring machine or user policies, which can be left behind after a crash, and covers fewer tools.

## Consequences

- It is a deterrent, not a barrier: a renamed copy of a tool isn't matched, and an administrator can still kill or disable the service with it, or with PowerShell. Since T-6.9 no tool can stop it cleanly during a strict session. The threat model records it as such.
- It closes the tools that stay open. A one-shot command, such as `sc stop`, `net stop` or `taskkill`, is ended only if a scan sees it, every 500 ms, before it is done, and it usually is done first (T-5.7 review), so the service itself refuses the stop request (#298).
- With the setting on, a strict session closes `mmc.exe`, so every management console (Event Viewer, Disk Management…) closes too, `perfmon.exe`, so Performance Monitor does, and `net.exe` closes for network commands as well. The setting's description says it closes these tools.
- The longest snapshot grows from 552 to 578 bytes, well within the 2,048-byte slot.
- `keitora_service::store::Settings` is `#[non_exhaustive]`, so later settings can be added without breaking code outside the crate that builds it from `Settings::default()`.
