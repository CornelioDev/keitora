# 0010 — Keep a session's time as active time on a fixed schedule

- **Status:** Accepted
- **Date:** 2026-11-10

## Context

The pomodoro engine (T-1.3) must report the phase, cycle and remaining time of a session at any moment, including a strict session whose end time is shown when it starts. The service may observe the engine late, the wall clock can be changed by the user, and the session must later survive a restart (T-1.7) without trusting a clock reading from before it.

## Decision

- A session's schedule is fixed when it starts. Every phase starts on its own; nothing waits for the user.
- The engine keeps the session's **active time**: time run, not paused, measured only on the monotonic clock. While running it stores the monotonic instant it started counting from plus the active time before it; while paused, just the frozen active time.
- `Engine::status` derives phase, cycle and remaining time from the active time with a few divisions, not a loop, so observing late is as cheap as observing on time and lands on the same phase.
- Only a pause or skipping a break changes the schedule. Skipping a short break starts a new segment at the next cycle with zero active time.
- All arithmetic saturates. A monotonic reading earlier than the stored instant counts as no time passing.

## Alternatives considered

- **Advance one phase per tick, each starting when it is noticed** — the schedule drifts later whenever the service is busy, and the end time shown at the start of a strict session becomes wrong.
- **Store wall-clock start and end times** — changing the system clock would end or shorten a session.

## Consequences

- The wall clock never affects a running session; it is only for history and display.
- A snapshot (T-1.7) stores the active time, the segment's first cycle, the preset and the lock, never a `MonotonicInstant`, whose origin changes at every service start.
- The service must give the engine one monotonic clock that never goes backwards or wraps (T-2.1, T-2.5): if it went backwards, a session would stand still until it caught up.
- Time while the machine is off is not counted by this model; whether and how to credit it is decided in [#19](https://github.com/CornelioDev/keitora/issues/19) (decided in T-5.4: never; see the T-5.4 addendum).

## Addendum (T-2.1): the service's monotonic source, and sleep

- The service's clock, `keitora_service::clock::SystemClock`, takes its monotonic reading from Windows' unbiased interrupt time (`QueryUnbiasedInterruptTime`, through `keitora-sys`, [ADR-0012](0012-isolate-unsafe-code-in-keitora-sys.md)): 64 bits in 100 ns units, so it doesn't wrap, and it ignores changes to the system time. The clock also never returns less than a reading it has already returned. `GetTickCount`, 32 bits, wraps after 49.7 days and is never used.
- That source stops while the machine sleeps or hibernates, so **time asleep or hibernated doesn't count toward a session's active time**, strict or not: a phase with 10 minutes left when the lid closes has 10 minutes left when the machine wakes up. This matches time while the machine is off, which isn't credited either ([ADR-0011](0011-validated-engine-snapshot.md)), and [#19](https://github.com/CornelioDev/keitora/issues/19) decides whether to credit either (it decided, in T-5.4, never to credit either; Modern Standby is in the T-5.4 addendum).
- `std::time::Instant` (QPC on Windows) was not chosen because the standard library leaves unspecified whether it counts time asleep, so the behavior couldn't be documented.
- The service creates one clock and shares it; no client chooses or moves it, and `keitora_core::clock::FakeClock` is banned outside tests in every crate but the pure ones, by `disallowed-types` in their `clippy.toml`.

## Addendum (T-5.4): #19 decided, a moved clock, and Modern Standby

- **[#19](https://github.com/CornelioDev/keitora/issues/19) is decided: a session counts only the active time the service observed.** Time while the machine is off, the service is stopped, or the machine sleeps or hibernates is never credited to a session, strict or not, and no wall-clock reading from before the gap is ever compared with one after it. Crediting that time would need such a comparison, and anyone who can change the clock, in Windows or in the firmware, could then end a strict session by moving the date forward while the machine is off. The cost is that a session gets longer by the time it was off or asleep, never shorter; waiting it out stays the only way through a strict session.
- **Moving the system clock never ends, shortens, lengthens or pauses a session**, forward or back, by any amount, while the service runs or while it is stopped; remaining times change only by the real time elapsed. Everything that decides a session's time or times its enforcement reads the monotonic clock, or waits on Windows' own monotonic timers: the engine's phases and remaining time, the checkpoint every 15 seconds (`CHECKPOINT_INTERVAL`), the extension heartbeat's 15-second window (ADR-0028), the runtime's tick and retries, and the process monitor's scans. The session's start time (`started_at_unix_ms`) is read once from the wall clock when the session starts, saved with every snapshot (ADR-0019) and never worked out again, so a moved clock doesn't move it either.
- **Wall time is for history and display only.** Moving the clock has these known effects, none of which changes or ends a session or unblocks anything:
  - history start times and block event times are recorded as the wall clock reads when they happen, so with a moved clock they are recorded at the moved time;
  - `GetHistory`'s ranges (today, the last week, the last month) are measured back from the current wall time, so a moved clock shows other entries in them;
  - the history and the block events are capped by count (`MAX_HISTORY_ENTRIES`, `MAX_BLOCK_EVENTS`), and the oldest by wall timestamp are dropped first, so an entry recorded with the clock moved back is dropped before older real ones;
  - log files are named and rotated by the UTC wall date; a moved clock writes to the file of the moved date, and as at most `MAX_LOG_FILES` (14) files are kept, moving the clock across many dates can delete older logs early;
  - the desktop app and the block page count down between two states from the service with the webview's or the browser's own clock (`Date.now()`), so their countdown can jump or stop until the next state; the service's remaining time doesn't change.
- **Tests.** The pure engine with a test clock whose wall reading jumps (`crates/keitora-core/tests/acceptance_t5_4.rs`), and the real clock changed for real (`crates/keitora-service/tests/acceptance_t5_4.rs`): `SystemClock` and the engine in one process, a strict session of the real `--console` service while its clock moves, and one restarted with its clock moved. The service's tests change the time of the whole machine, so they run only elevated and when asked for (`CI`, or `KEITORA_TEST_CHANGE_CLOCK=1`).
- **Modern Standby (S0 low power idle).** On a machine with Modern Standby, Windows' "Sleep" is not S3: the system "is still in S0 (a fully running state, ready and able to do work)" ([Modern Standby vs S3](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-vs-s3)), though Microsoft "conceptualizes modern sleep as equivalent to traditional S3 sleep" ([Modern Standby](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby)). `QueryUnbiasedInterruptTime` "reflects only the time that the system is in the working state" and excludes "time the system spends in sleep or hibernation" ([QueryUnbiasedInterruptTime](https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-queryunbiasedinterrupttime), [Interrupt Time](https://learn.microsoft.com/en-us/windows/win32/sysinfo/interrupt-time)). None of these pages says whether the unbiased interrupt time advances during Modern Standby, so it is **unspecified**, and Keitora promises neither. So the T-2.1 addendum's example, 10 minutes left when the lid closes and 10 minutes left on waking, is documented for S3 sleep and hibernation only; on a Modern Standby machine the phase may have less left. Either answer is safe for a strict session:
  - if it stops, time in standby isn't credited, as with S3 sleep: the session only gets longer;
  - if it advances, time in standby counts like any other real time. During it the screen is off and Windows stops desktop apps ([Modern Standby vs S3](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/modern-standby-vs-s3)), and waking ends it, so no blocked program or site can be used meanwhile: it is the same as waiting with the machine idle, which strict mode allows.

  In neither case does the wall clock take part, and a session still ends only once its full active time has run.
