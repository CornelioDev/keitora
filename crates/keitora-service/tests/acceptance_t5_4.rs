// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.4: clock-change resistance, with the real
//! system clock changed for real.
//!
//! The end-to-end tests drive the real `keitora-service --console` through
//! T-2.9's harness (`acceptance_t2_9/harness.rs`), over the real pipe, the
//! way a client does; the first test runs the service's clock and the engine
//! in this process. The pure engine with a test clock is covered in
//! `crates/keitora-core/tests/acceptance_t5_4.rs`.
//!
//! # These tests move the system clock
//!
//! Changing the system time needs `SeSystemtimePrivilege`, which only an
//! elevated prompt holds, and it changes the time of the whole machine for
//! a few seconds. So the tests run only when this process holds that
//! privilege **and** they are asked for: the `CI` variable is set (GitHub's
//! Windows runner is elevated, as T-5.2's and T-5.3's tests rely on) or
//! `KEITORA_TEST_CHANGE_CLOCK=1`. Otherwise each prints that it was skipped
//! and passes; asked for without the privilege, it fails.
//!
//! The clock is always put back: [`ClockShift`] records the true time when
//! it is created and measures the time since on the monotonic
//! `std::time::Instant`, never on the moved wall clock, and puts the clock
//! back to that true time when the test ends, also when it fails or times
//! out (on drop). Should putting it back fail, it says so loudly; Windows'
//! "Sync now" (Settings > Time & language > Date & time) fixes it. The
//! change itself is made by Windows PowerShell calling `SetSystemTime`, as
//! test code has no `unsafe` (ADR-0012) and the product needs no API to
//! change the clock. Before its first move, [`ClockShift`] stops the
//! services that would put the clock right while the test looks, Hyper-V's
//! time synchronization (`vmictimesync`, on a virtual machine such as CI's
//! runner) and Windows Time (`W32Time`), if they run, and starts them again
//! once the clock is back, on drop too; Windows Time then synchronizes the
//! clock again. A test that moves the clock holds
//! [`harness::one_at_a_time`], so no two of them move it at once; Cargo
//! runs test binaries one after another, so no other suite sees the moved
//! clock.
//!
//! # The API these tests expect
//!
//! Nothing new: `keitora_service::clock::SystemClock` (T-2.1),
//! `keitora_core::engine` (T-1.3), the `--console` binary and the pipe
//! (T-2.1, T-2.4, T-2.5, T-2.6, T-2.7) and T-2.9's harness.
//!
//! # Criteria covered
//!
//! The rule decided for #19 in T-5.4: a session counts only active time the
//! service observed; moving the system clock forward or back never ends,
//! shortens, lengthens or pauses a running session, strict or not, and never
//! changes its remaining time beyond the real time elapsed.
//!
//! - **CC2** (roadmap: "remaining time uses the monotonic clock") — with the
//!   system time moved a day forward and then an hour back, `SystemClock`'s
//!   monotonic reading keeps following real time while its wall reading
//!   follows the system time, and a strict session on it loses only the
//!   real time elapsed and stays strict:
//!   `system_clock_and_engine_count_real_time_when_the_system_time_changes`
//!   (elevated, opted in).
//! - **CC3** (roadmap: "integration test") — a strict session started over
//!   the pipe, with the system time moved a day forward (past the whole
//!   session's end), then an hour back (before the session started), then
//!   put right: after each it is still the same running, strict first
//!   focus, with the same start time, its phase's and whole session's
//!   remaining time down by about the real time elapsed and no more; a stop
//!   and an edit of its blocklist are still refused; a dummy program on its
//!   blocklist is still ended in under a second; no subscriber is told of a
//!   change to the session or its end, and no history entry is written:
//!   `moving_the_system_clock_forward_and_back_neither_ends_nor_shortens_nor_unlocks_a_strict_session`
//!   (elevated, opted in).
//! - **CC4** (#19: time while off is never credited, nor is a clock moved
//!   while it was off) — the console service stopped and started again
//!   with the system time a day forward, then an hour back: the restored
//!   session is the same strict focus with the same start time, has lost
//!   no more than the real time it ran and regained nothing, refuses a
//!   stop and still ends a dummy:
//!   `a_strict_session_restarted_while_the_system_clock_is_moved_keeps_its_time_and_lock`
//!   (elevated, opted in).
//!
//! # Verified by review, not here
//!
//! - **Sleep, hibernation and Modern Standby** — time asleep, hibernated or
//!   in Modern Standby is never credited. `QueryUnbiasedInterruptTime`
//!   stops in sleep and hibernation; what it does in Modern Standby (S0 low
//!   power idle) is for the developer to document (ADR-0010, threat model).
//!   No test can put the machine to sleep.
//! - **The decision is recorded** — ADR-0010 closes #19's question ("credit
//!   time off?": no) and the threat model's "Change the system clock" row
//!   states the rule above.
//! - **Wall-time consumers** — history start times, block event times,
//!   `GetHistory`'s ranges and the daily log files follow the wall clock,
//!   for display only; none of them ends, shortens or unblocks a session.

#![cfg(test)]
// `--console` exists only in builds with debug assertions (T-2.1).
#![cfg(debug_assertions)]

#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use keitora_core::clock::Clock;
use keitora_core::engine::{
    Engine, LockKind, LockReason as CoreLockReason, Phase as CorePhase, PomodoroPreset,
};
use keitora_core::model::Blocklist;
use keitora_ipc::{
    Event, HistoryRange, LockReason, PageRequest, Phase, ProtocolError, Request, Response,
    SessionState, ValidatedBlocklist,
};
use keitora_service::clock::SystemClock;

use self::harness::{
    Client, ConsoleService, Dummy, OBSERVE, Sandbox, WAIT, app_blocklist, block_on, dummy_name,
    file_name, one_at_a_time, wait_for_engine,
};

/// The name of this suite's folder under Cargo's temporary folder.
const SUITE: &str = "acceptance_t5_4";

/// The variable that asks for these tests outside CI.
const OPT_IN_ENV: &str = "KEITORA_TEST_CHANGE_CLOCK";

/// The id of the blocklist the strict sessions use.
const WORK: &str = "work";

/// A day, in milliseconds: past the whole of the tests' session (130 min).
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// An hour, in milliseconds.
const HOUR_MS: i64 = 60 * 60 * 1000;

/// What a remaining time may differ from the test's measurement by: whole
/// milliseconds on the wire and the interrupt time's 15.6 ms steps.
const SLACK: Duration = Duration::from_millis(250);

/// How far the system clock may be from where a test put it: the time a
/// `SetSystemTime` call takes, and Windows' own small corrections.
const CLOCK_TOLERANCE_MS: i64 = 5_000;

/// The C#, compiled by Windows PowerShell, that moves the system clock by
/// `ticks` (100 ns units) from its current reading, read and set at once.
/// It returns 0, or the Windows error.
const SET_TIME_CSHARP: &str = r#"
[StructLayout(LayoutKind.Sequential)]
private struct SYSTEMTIME {
    public ushort Year, Month, DayOfWeek, Day, Hour, Minute, Second, Milliseconds;
}
[DllImport("kernel32.dll", SetLastError = true)]
private static extern bool SetSystemTime(ref SYSTEMTIME time);
public static int Shift(long ticks) {
    DateTime t = DateTime.UtcNow.AddTicks(ticks);
    SYSTEMTIME s = new SYSTEMTIME {
        Year = (ushort)t.Year, Month = (ushort)t.Month, DayOfWeek = (ushort)t.DayOfWeek,
        Day = (ushort)t.Day, Hour = (ushort)t.Hour, Minute = (ushort)t.Minute,
        Second = (ushort)t.Second, Milliseconds = (ushort)t.Millisecond };
    return SetSystemTime(ref s) ? 0 : Marshal.GetLastWin32Error();
}
"#;

/// The PowerShell that compiles [`SET_TIME_CSHARP`] and runs it. Both the
/// C# and the shift come through the environment, so no quoting reaches the
/// command line.
const SET_TIME_SCRIPT: &str = "
$ErrorActionPreference = 'Stop'
Add-Type -Namespace ZqKeitoraT54 -Name Clock -MemberDefinition $env:KEITORA_T54_CSHARP
$code = [ZqKeitoraT54.Clock]::Shift([long]$env:KEITORA_T54_TICKS)
if ($code -ne 0) { [Console]::Error.WriteLine('SetSystemTime failed with Windows error ' + $code); exit 3 }
";

/// The services that would put a moved clock right while a test looks:
/// Hyper-V's time synchronization, on a virtual machine such as CI's
/// runner, and Windows Time.
const TIME_SYNC_SERVICES: [&str; 2] = ["vmictimesync", "W32Time"];

/// The PowerShell that stops the service named in `KEITORA_T54_SERVICE` if
/// it exists and isn't stopped, and then writes `stopped`.
const STOP_SERVICE_SCRIPT: &str = "
$ErrorActionPreference = 'Stop'
$service = Get-Service -Name $env:KEITORA_T54_SERVICE -ErrorAction SilentlyContinue
if ($null -ne $service -and $service.Status -ne 'Stopped') {
    Stop-Service -InputObject $service -Force
    $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    [Console]::Out.Write('stopped')
}
# A service that doesn't exist leaves $? false, which would exit with 1.
exit 0
";

/// The PowerShell that starts the service named in `KEITORA_T54_SERVICE`.
const START_SERVICE_SCRIPT: &str = "
$ErrorActionPreference = 'Stop'
Start-Service -Name $env:KEITORA_T54_SERVICE
";

// ---------------------------------------------------------------------------
// Moving the system clock
// ---------------------------------------------------------------------------

/// A program of `System32`.
fn system32(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot is set"))
        .join("System32")
        .join(name)
}

/// Whether this process holds `SeSystemtimePrivilege`, which changing the
/// system time needs: an elevated administrator does, a standard user or a
/// non-elevated administrator doesn't. Privilege names aren't translated.
fn holds_systemtime_privilege() -> bool {
    let output = Command::new(system32("whoami.exe"))
        .args(["/priv", "/fo", "csv", "/nh"])
        .output()
        .expect("runs whoami");
    assert!(output.status.success(), "whoami /priv failed");
    String::from_utf8_lossy(&output.stdout).contains("\"SeSystemtimePrivilege\"")
}

/// Whether `test` may move the system clock: it was asked for (`CI` or
/// [`OPT_IN_ENV`]) and this process can. Prints that it is skipped if it
/// wasn't asked for; fails it if it was but can't.
fn may_move_the_clock(test: &str) -> bool {
    let asked = std::env::var_os("CI").is_some()
        || std::env::var(OPT_IN_ENV).is_ok_and(|value| value == "1");
    if !asked {
        eprintln!(
            "skipped {test}: it moves the system clock for a few seconds; run it from an \
             elevated prompt with {OPT_IN_ENV}=1 (CI runs it)"
        );
        return false;
    }
    assert!(
        holds_systemtime_privilege(),
        "{test} moves the system clock, which needs SeSystemtimePrivilege: run it from an \
         elevated prompt (CI must run these tests elevated)"
    );
    true
}

/// Runs `script` in Windows PowerShell with the variables `env`, and
/// returns what it wrote; `Err` says why it failed.
fn run_powershell(script: &str, env: &[(&str, &str)]) -> Result<String, String> {
    let powershell = system32(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut command = Command::new(powershell);
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        // PowerShell 7's module path, inherited from a `pwsh` that runs the
        // tests, breaks Windows PowerShell.
        .env_remove("PSModulePath");
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command
        .output()
        .map_err(|error| format!("couldn't run PowerShell: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "PowerShell failed ({}): {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// Moves the system clock by `ms` milliseconds (back if negative) from its
/// current reading. `Err` says why it couldn't.
fn move_system_clock_by(ms: i64) -> Result<(), String> {
    let ticks = ms.checked_mul(10_000).ok_or("a shift too large")?;
    run_powershell(
        SET_TIME_SCRIPT,
        &[
            ("KEITORA_T54_CSHARP", SET_TIME_CSHARP),
            ("KEITORA_T54_TICKS", &ticks.to_string()),
        ],
    )
    .map(drop)
}

/// Stops the service `name` if it runs; `Ok(true)` if it did.
fn stop_service(name: &str) -> Result<bool, String> {
    run_powershell(STOP_SERVICE_SCRIPT, &[("KEITORA_T54_SERVICE", name)])
        .map(|written| written.contains("stopped"))
}

/// Starts the service `name`.
fn start_service(name: &str) -> Result<(), String> {
    run_powershell(START_SERVICE_SCRIPT, &[("KEITORA_T54_SERVICE", name)]).map(drop)
}

/// Signed milliseconds from `truth` to `time`: positive if `time` is later.
fn signed_ms(time: SystemTime, truth: SystemTime) -> i64 {
    match time.duration_since(truth) {
        Ok(ahead) => i64::try_from(ahead.as_millis()).expect("a representable offset"),
        Err(behind) => i64::try_from(behind.duration().as_millis())
            .expect("a representable offset")
            .checked_neg()
            .expect("a representable offset"),
    }
}

/// The system clock, moved by a test and always put back.
///
/// It takes the system time to be right when it is created, and from then
/// on knows the true time from the monotonic `Instant`, so putting the clock
/// back never depends on the moved wall clock. Dropping it puts the clock
/// back if it was moved, whether the test passed, failed or timed out.
///
/// Before the first move it stops the time synchronization services that
/// run ([`TIME_SYNC_SERVICES`]), and it starts them again once the clock is
/// back, on drop too.
struct ClockShift {
    /// The system time when it was created, taken as true.
    true_at_start: SystemTime,
    /// The monotonic time since then.
    since_start: Instant,
    /// Whether the clock may be away from the true time.
    moved: Cell<bool>,
    /// The time synchronization services it stopped, to start again.
    stopped_sync: RefCell<Vec<&'static str>>,
}

impl ClockShift {
    fn new() -> Self {
        Self {
            true_at_start: SystemTime::now(),
            since_start: Instant::now(),
            moved: Cell::new(false),
            stopped_sync: RefCell::new(Vec::new()),
        }
    }

    /// The true time now.
    fn true_now(&self) -> SystemTime {
        self.true_at_start
            .checked_add(self.since_start.elapsed())
            .expect("a representable time")
    }

    /// How far the system clock is from the true time, in milliseconds.
    fn offset_ms(&self) -> i64 {
        signed_ms(SystemTime::now(), self.true_now())
    }

    /// Puts the system clock `target_ms` away from the true time (back if
    /// negative). The shift is worked out from the clock's current offset,
    /// which doesn't change while PowerShell starts.
    fn try_set_offset(&self, target_ms: i64) -> Result<(), String> {
        let by = target_ms
            .checked_sub(self.offset_ms())
            .ok_or("an offset too large")?;
        move_system_clock_by(by)?;
        let reached = self.offset_ms();
        if reached.abs_diff(target_ms) <= CLOCK_TOLERANCE_MS.unsigned_abs() {
            Ok(())
        } else {
            Err(format!(
                "the system clock is {reached} ms from the true time, not {target_ms} ms"
            ))
        }
    }

    /// Puts the system clock `target_ms` away from the true time, failing
    /// the test if it can't.
    fn set_offset(&self, target_ms: i64, what: &str) {
        if !self.moved.get() {
            self.stop_time_sync();
        }
        self.moved.set(true);
        if let Err(error) = self.try_set_offset(target_ms) {
            panic!("test setup: couldn't move the system clock {what}: {error}");
        }
    }

    /// Stops each of [`TIME_SYNC_SERVICES`] that runs, so that nothing puts
    /// the moved clock right, and remembers it; fails the test if one can't
    /// be stopped.
    fn stop_time_sync(&self) {
        for name in TIME_SYNC_SERVICES {
            match stop_service(name) {
                Ok(true) => self.stopped_sync.borrow_mut().push(name),
                Ok(false) => {}
                Err(error) => {
                    // It may have stopped all the same: started again later.
                    self.stopped_sync.borrow_mut().push(name);
                    panic!(
                        "test setup: couldn't stop the time synchronization service {name}, \
                         which would put the moved clock right during the test: {error}"
                    );
                }
            }
        }
    }

    /// Starts again the time synchronization services it stopped; `Err`
    /// names those it couldn't.
    fn try_start_time_sync(&self) -> Result<(), String> {
        let stopped = std::mem::take(&mut *self.stopped_sync.borrow_mut());
        let failed: Vec<String> = stopped
            .into_iter()
            .filter_map(|name| {
                start_service(name)
                    .err()
                    .map(|error| format!("{name}: {error}"))
            })
            .collect();
        if failed.is_empty() {
            Ok(())
        } else {
            Err(failed.join("; "))
        }
    }

    /// Fails the test unless the system clock is still `target_ms` away
    /// from the true time: nothing put it back while the test looked.
    fn assert_offset(&self, target_ms: i64, what: &str) {
        let offset = self.offset_ms();
        assert!(
            offset.abs_diff(target_ms) <= CLOCK_TOLERANCE_MS.unsigned_abs(),
            "{what}: the system clock is {offset} ms from the true time, not {target_ms} ms: \
             something (time synchronization?) moved it during the test, which then tested \
             nothing"
        );
    }

    /// Puts the system clock back to the true time; `Err` if it couldn't,
    /// after three tries.
    fn try_restore(&self) -> Result<(), String> {
        let mut last = String::new();
        for _ in 0..3 {
            match self.try_set_offset(0) {
                Ok(()) => {
                    self.moved.set(false);
                    return Ok(());
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Puts the system clock back to the true time, failing the test if it
    /// can't.
    fn restore(&self) {
        let restored = self.try_restore();
        let started = self.try_start_time_sync();
        if let Err(error) = restored {
            panic!("{}", restore_failed(&error));
        }
        if let Err(error) = started {
            panic!("{}", start_sync_failed(&error));
        }
    }
}

/// What to say when a time synchronization service couldn't be started
/// again.
fn start_sync_failed(error: &str) -> String {
    format!(
        "COULDN'T START THE TIME SYNCHRONIZATION SERVICES AGAIN ({error}): start them in \
         services.msc (Windows Time, Hyper-V Time Synchronization Service)"
    )
}

/// What to say when the clock couldn't be put back.
fn restore_failed(error: &str) -> String {
    format!(
        "COULDN'T PUT THE SYSTEM CLOCK BACK ({error}): set the time again in Settings > Time & \
         language > Date & time (\"Sync now\")"
    )
}

impl Drop for ClockShift {
    fn drop(&mut self) {
        let mut problems = Vec::new();
        if self.moved.get()
            && let Err(error) = self.try_restore()
        {
            problems.push(restore_failed(&error));
        }
        // Also when the clock was never moved: stopping may have failed
        // half-way.
        if let Err(error) = self.try_start_time_sync() {
            problems.push(start_sync_failed(&error));
        }
        if problems.is_empty() {
            return;
        }
        let message = problems.join("\n");
        if thread::panicking() {
            eprintln!("{message}");
        } else {
            panic!("{message}");
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers: requests and readings
// ---------------------------------------------------------------------------

/// `duration` in whole milliseconds.
fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).expect("a short duration")
}

/// The request that starts the tests' strict session: 25 minutes of focus
/// on `WORK`, locked until the timer ends; 130 minutes in all.
fn strict_start() -> Request {
    Request::StartSession {
        blocklist_id: WORK.to_owned(),
        preset: PomodoroPreset::new(25, 5, 15, 4).expect("test setup: a valid preset"),
        lock: LockKind::UntilTimerEnds,
    }
}

/// The refusal of a strict session.
fn strict_locked() -> Response {
    Response::Error {
        error: ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        },
    }
}

/// The blocklist `WORK`, blocking the program named `exe`.
fn work_list(exe: &str) -> Blocklist {
    app_blocklist(WORK, "Work", &[exe])
}

/// Stores `blocklist` through `client`.
async fn upsert(client: &mut Client, blocklist: &Blocklist) {
    let blocklist = ValidatedBlocklist::new(blocklist.clone()).expect("a valid blocklist");
    assert_eq!(
        client.call(Request::UpsertBlocklist { blocklist }).await,
        Response::Ok,
        "test setup: stores the blocklist"
    );
}

/// Fails the test unless a stop, and an edit of the session's blocklist,
/// are refused as during a strict session.
async fn assert_still_locked(client: &mut Client, exe: &str, what: &str) {
    assert_eq!(
        client.call(Request::StopSession { text: None }).await,
        strict_locked(),
        "{what}: a stop must still be refused"
    );
    let loosened =
        ValidatedBlocklist::new(work_list(&format!("loosened-{exe}"))).expect("a valid blocklist");
    assert_eq!(
        client
            .call(Request::UpsertBlocklist {
                blocklist: loosened,
            })
            .await,
        strict_locked(),
        "{what}: editing the session's blocklist must still be refused"
    );
}

/// Fails the test unless the history holds no session: none ended.
async fn assert_no_history(client: &mut Client, what: &str) {
    let page = PageRequest::new(0, 100).expect("a valid page");
    match client
        .call(Request::GetHistory {
            range: HistoryRange::All,
            page,
        })
        .await
    {
        Response::History { items, .. } => {
            assert!(items.is_empty(), "{what}: no session ended: {items:?}");
        }
        other => panic!("{what}: GetHistory answered {other:?}"),
    }
}

/// The session's state, with when it was asked for and answered.
struct Reading {
    state: SessionState,
    sent: Instant,
    answered: Instant,
}

/// Asks for the session's state.
async fn read(client: &mut Client) -> Reading {
    let sent = Instant::now();
    let state = match client.call(Request::GetState).await {
        Response::State { state } => state,
        other => panic!("GetState answered {other:?}"),
    };
    Reading {
        state,
        sent,
        answered: Instant::now(),
    }
}

/// Fails the test unless `state` is the tests' strict session, running in
/// its first focus.
fn assert_strict_focus(state: &SessionState, what: &str) {
    assert_eq!(state.phase, Phase::Focus, "{what}: {state:?}");
    assert_eq!(state.cycle, 1, "{what}: {state:?}");
    assert!(!state.paused, "{what}: the session must not be paused");
    assert_eq!(
        state.lock,
        Some(LockKind::UntilTimerEnds),
        "{what}: {state:?}"
    );
    assert_eq!(
        state.blocklist_id.as_deref(),
        Some(WORK),
        "{what}: {state:?}"
    );
}

/// The phase's and the whole session's remaining time in `state`.
fn remaining(state: &SessionState) -> [(&'static str, u64); 2] {
    [
        ("the phase's remaining time", state.remaining_ms),
        (
            "the whole session's remaining time",
            state
                .session_remaining_ms
                .expect("a running session has a remaining time"),
        ),
    ]
}

/// Fails the test unless each remaining time went down from `before` to
/// `after` by at least `least` and at most `most`, give or take [`SLACK`].
fn assert_went_down_by(
    before: &SessionState,
    after: &SessionState,
    least: Duration,
    most: Duration,
    what: &str,
) {
    for ((name, was), (_, is)) in remaining(before).into_iter().zip(remaining(after)) {
        let lowest = was.saturating_sub(ms(most).checked_add(ms(SLACK)).expect("in range"));
        let highest = was
            .saturating_sub(ms(least))
            .checked_add(ms(SLACK))
            .expect("in range");
        assert!(
            (lowest..=highest).contains(&is),
            "{what}: {name} went from {was} ms to {is} ms; with {least:?} to {most:?} of real \
             time between, it must be {lowest} to {highest} ms"
        );
    }
}

/// Fails the test unless, from `first` to `later`, the session lost only
/// the real time between the two readings, and kept its start time.
fn assert_only_real_time_passed(first: &Reading, later: &Reading, what: &str) {
    assert_eq!(
        later.state.started_at_unix_ms, first.state.started_at_unix_ms,
        "{what}: the session's start time must not move"
    );
    let least = later.sent.saturating_duration_since(first.answered);
    let most = later.answered.saturating_duration_since(first.sent);
    assert_went_down_by(&first.state, &later.state, least, most, what);
}

/// Fails the test unless a session restored after a clean stop begun at
/// `stopping` lost no more than the real time since `before` and regained
/// none of the time it ran before the stop, and kept its start time.
fn assert_restored_without_credit(
    before: &Reading,
    stopping: Instant,
    after: &Reading,
    what: &str,
) {
    assert_eq!(
        after.state.started_at_unix_ms, before.state.started_at_unix_ms,
        "{what}: the session's start time must not move"
    );
    // It ran at least until the stop began, and a clean stop saves a last
    // checkpoint (T-2.5); it can't have run longer than the real time.
    let least = stopping.saturating_duration_since(before.answered);
    let most = after.answered.saturating_duration_since(before.sent);
    assert_went_down_by(&before.state, &after.state, least, most, what);
}

/// Every event `client` gets until none comes for a second.
async fn drain_events(client: &mut Client) -> Vec<Event> {
    let mut events = Vec::new();
    while let Some(event) = client.next_event(Duration::from_secs(1)).await {
        events.push(event);
    }
    events
}

// ---------------------------------------------------------------------------
// CC2 — the service's clock and the engine, in this process
// ---------------------------------------------------------------------------

#[test]
fn system_clock_and_engine_count_real_time_when_the_system_time_changes() {
    if !may_move_the_clock("system_clock_and_engine_count_real_time_when_the_system_time_changes") {
        return;
    }
    let _one = one_at_a_time();
    let shift = ClockShift::new();
    let clock = SystemClock::new();
    let mut engine = Engine::new();
    engine
        .start(
            PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset"),
            LockKind::UntilTimerEnds,
            &clock,
        )
        .expect("a strict session starts on the system clock");
    let monotonic_start = clock.monotonic();
    let real_start = Instant::now();
    let wall_start = clock.wall();
    let remaining_start = engine.status(&clock).remaining();

    for (what, offset) in [
        ("a day forward", DAY_MS),
        ("an hour back, before the session started", -HOUR_MS),
    ] {
        shift.set_offset(offset, what);
        let real_least = real_start.elapsed();
        let monotonic = clock
            .monotonic()
            .checked_duration_since(monotonic_start)
            .expect("the monotonic reading never goes backwards");
        let status = engine.status(&clock);
        let wall = clock.wall();
        let real_most = real_start.elapsed();

        assert!(
            monotonic + SLACK >= real_least && monotonic <= real_most + SLACK,
            "system clock moved {what}: the monotonic reading moved {monotonic:?} in \
             {real_least:?} to {real_most:?} of real time"
        );
        let wall_moved =
            signed_ms(wall, wall_start) - i64::try_from(ms(real_most)).expect("a short duration");
        assert!(
            wall_moved.abs_diff(offset) <= CLOCK_TOLERANCE_MS.unsigned_abs() * 2,
            "system clock moved {what}: the wall reading must follow the system time \
             ({wall_moved} ms off the real time, expected about {offset} ms)"
        );
        assert_eq!(
            (status.phase(), status.cycle(), status.is_paused()),
            (CorePhase::Focus, 1, false),
            "system clock moved {what}"
        );
        assert!(
            status.remaining() + real_least <= remaining_start + SLACK
                && status.remaining() + real_most + SLACK >= remaining_start,
            "system clock moved {what}: {:?} left, from {remaining_start:?}, after \
             {real_least:?} to {real_most:?} of real time",
            status.remaining()
        );
        assert_eq!(
            engine.can_stop(&clock),
            Err(CoreLockReason::UntilTimerEnds),
            "system clock moved {what}: the session is still strict"
        );
    }
    shift.restore();
}

// ---------------------------------------------------------------------------
// CC3 — a strict session of the real service, the clock moved while it runs
// ---------------------------------------------------------------------------

#[test]
fn moving_the_system_clock_forward_and_back_neither_ends_nor_shortens_nor_unlocks_a_strict_session()
{
    let test = "moving_the_system_clock_forward_and_back_neither_ends_nor_shortens_nor_unlocks_a_strict_session";
    if !may_move_the_clock(test) {
        return;
    }
    let _one = one_at_a_time();
    let s = Sandbox::new(SUITE, "clock_moved_while_running");
    let path = s.dummy(&dummy_name("t54-run"));
    let exe = file_name(&path);
    let shift = ClockShift::new();

    block_on(async {
        let service = ConsoleService::start(&s).await;
        wait_for_engine(WAIT).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &work_list(&exe)).await;
        assert_eq!(
            client.call(strict_start()).await,
            Response::Ok,
            "the strict session starts"
        );
        let mut watcher = Client::connect().await;
        watcher.subscribe().await;
        Dummy::launch(&path).assert_closed_in_time("before the clock moves");
        let start = read(&mut client).await;
        assert_strict_focus(&start.state, "before the clock moves");

        let mut previous = read(&mut client).await;
        for (what, offset) in [
            ("a day forward, past the session's end", DAY_MS),
            ("an hour back, before the session started", -HOUR_MS),
        ] {
            shift.set_offset(offset, what);
            // Ticks, checkpoints and scans run on the moved clock.
            tokio::time::sleep(OBSERVE).await;
            let now = read(&mut client).await;
            assert_strict_focus(&now.state, what);
            assert_only_real_time_passed(&previous, &now, what);
            assert_only_real_time_passed(&start, &now, what);
            assert_still_locked(&mut client, &exe, what).await;
            Dummy::launch(&path).assert_closed_in_time(what);
            shift.assert_offset(offset, what);
            previous = now;
        }

        shift.restore();
        let what = "the clock put right";
        let now = read(&mut client).await;
        assert_strict_focus(&now.state, what);
        assert_only_real_time_passed(&start, &now, what);
        assert_still_locked(&mut client, &exe, what).await;
        Dummy::launch(&path).assert_closed_in_time(what);
        assert_no_history(&mut client, what).await;

        let changes: Vec<Event> = drain_events(&mut watcher)
            .await
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    Event::StateChanged { .. } | Event::SessionEnded { .. }
                )
            })
            .collect();
        assert!(
            changes.is_empty(),
            "moving the clock must not change or end the session: {changes:?}"
        );
        service.stop();
    });
}

// ---------------------------------------------------------------------------
// CC4 — a strict session restored while the clock is moved
// ---------------------------------------------------------------------------

#[test]
fn a_strict_session_restarted_while_the_system_clock_is_moved_keeps_its_time_and_lock() {
    let test = "a_strict_session_restarted_while_the_system_clock_is_moved_keeps_its_time_and_lock";
    if !may_move_the_clock(test) {
        return;
    }
    let _one = one_at_a_time();
    let s = Sandbox::new(SUITE, "clock_moved_across_a_restart");
    let path = s.dummy(&dummy_name("t54-restart"));
    let exe = file_name(&path);
    let shift = ClockShift::new();

    block_on(async {
        let mut service = ConsoleService::start(&s).await;
        wait_for_engine(WAIT).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &work_list(&exe)).await;
        assert_eq!(
            client.call(strict_start()).await,
            Response::Ok,
            "the strict session starts"
        );
        let mut before = read(&mut client).await;
        assert_strict_focus(&before.state, "before the clock moves");

        for (what, offset) in [
            ("restarted a day forward, past the session's end", DAY_MS),
            (
                "restarted an hour back, before the session started",
                -HOUR_MS,
            ),
        ] {
            shift.set_offset(offset, what);
            drop(client);
            let stopping = Instant::now();
            service.stop();
            service = ConsoleService::start(&s).await;
            wait_for_engine(WAIT).await;
            client = Client::connect().await;
            let after = read(&mut client).await;
            assert_strict_focus(&after.state, what);
            assert_restored_without_credit(&before, stopping, &after, what);
            assert_still_locked(&mut client, &exe, what).await;
            Dummy::launch(&path).assert_closed_in_time(what);
            shift.assert_offset(offset, what);
            before = after;
        }

        shift.restore();
        assert_no_history(&mut client, "the clock put right").await;
        service.stop();
    });
}
