# 0031 — The service asserts its own automatic start and recovery actions

- **Status:** Accepted
- **Date:** 2026-12-23

## Context

A strict session lives in the service ([ADR-0001](0001-privileged-service-as-source-of-truth.md)). If the service dies, nothing is enforced until it runs again: the session comes back from its snapshot ([ADR-0019](0019-restore-a-session-after-a-restart-and-fail-closed.md)), but only once something starts the service. Two settings of the Service Control Manager (SCM) decide that: the start type, which decides whether it runs at boot, and the failure actions, which decide whether the SCM restarts it after it dies. Killing a `SYSTEM` process takes an administrator, but a crash or a bug that ends the process has the same effect.

There is no installer yet. T-6.1's MSI will register the service, but until then it is registered by hand (`sc.exe create`), with whatever start type and no failure actions. An administrator can also change either setting at any time.

A panic while the service starts its engine or its monitor ran outside `catch_unwind` (#192, F2 review N3). In service mode the runtime runs under `service_main`, which `windows-service` calls from an `extern "system"` function, so such a panic aborts the process. With restart actions, a panic that happens at every start would become a restart loop.

## Decision

- **Asserted at every start, in service mode only.** `service_main` applies `keitora_service::recovery::SCM_CONFIG` to the `Keitora` service with `apply_scm_config`, after it reports itself running (so a slow SCM can't make its start time out) and before the runtime runs. `--console` never touches the SCM. So whatever registered the service, and whatever an administrator changed since, the next start puts it back.
- **The values.**
  - Start type Automatic (`SERVICE_AUTO_START`), delayed auto-start off: a delayed start runs a couple of minutes after the other automatic services, which leaves the computer unprotected after a user signs in.
  - Three restart actions, after 1 s, 5 s and 30 s. The SCM repeats the last action for every later failure, so a service that keeps failing is restarted every 30 s, never in a tight loop and never given up on. The failure count resets after a day (86 400 s) without failures.
  - No reboot message and no command: both are set to empty strings, which removes earlier ones. In `windows-service`, `None` means "leave unchanged".
  - Failure actions on non-crash failures on (`SERVICE_CONFIG_FAILURE_ACTIONS_FLAG`): a stop that reports a non-zero exit code counts as a failure, as a crash does. A clean stop through the SCM reports 0 and isn't restarted.
- **Nothing else changes.** Binary path, account, display name, dependencies, error control and description stay as installed. `windows-service`'s `Service::change_config` takes a whole `ServiceInfo` and writes every field, so the start type is set by `keitora_sys::services::change_service_start_type`, a safe wrapper around `ChangeServiceConfigW` that passes `SERVICE_NO_CHANGE` and null pointers for every other setting ([ADR-0012](0012-isolate-unsafe-code-in-keitora-sys.md)). It takes a `&windows_service::service::Service`, whose borrow keeps the handle open for the call, so `keitora-sys` now depends on `windows-service`. The other three settings use `windows-service`'s `ChangeServiceConfig2W` calls, which change one setting each.
- **Never a reason not to run.** Every setting is tried even if one fails; the error names the ones that failed and keeps the first Windows error as its source. `service_main` logs it, or a panic, and runs all the same.
- **A panic while starting is a failed attempt (#192).** `runtime.rs` runs starting the pipe server, the engine and the monitor, adding the extension to the force-install lists, and each tick's monitor check and policy step under `catch_unwind`. A panic is logged and retried like the failures those steps already return: the pipe every 5 s, the engine with the store's backoff (1 s doubling to 30 s), the monitor every tick. If the panic comes after the monitor's threads started (the only step after that is logging that it started), `ProcessMonitor` stops and joins them before the panic goes on, so a later attempt never runs beside them.

## Alternatives considered

- **Leave it to the installer (T-6.1).** Nothing would set it until then, and an administrator's change would last until the next reinstall. T-6.1 still registers the service as Automatic, which the very first boot needs before the service has ever run.
- **`Service::change_config` with the queried configuration.** It would write back the binary path, account and display name it read, with a race against a concurrent change, and it can't keep the account's password, which `QueryServiceConfigW` doesn't return.
- **Writing the service's registry key directly.** Unsupported: the SCM reads it at boot and keeps its own copy meanwhile.
- **A restart with no delay, or a reboot action.** No delay can turn a fault at start into a busy loop; a reboot is out of proportion and would hand an attacker a way to force one.
- **Leave non-crash failures alone.** A stop with an error, such as the refusal to run when the DLL search order can't be restricted, would then never be retried.

## Consequences

- With [ADR-0019](0019-restore-a-session-after-a-restart-and-fail-closed.md), a service that dies is back within about a second, restores its session with the active time it had, and enforces it again; time while it was down doesn't count toward the session. The "Kill the service" row of the threat model is covered by recovery from F5 on.
- The code and T-6.1's MSI must agree: whatever the MSI sets, the service sets these values at its first start. Changing them is a code change.
- An administrator can still disable the service and then stop or kill it, which stops recovery; administrators are outside what strict mode defends against.
- A service that refuses to run (DLL search order) is restarted every 30 s once failure actions are set, logging its refusal each time. The daily log files and their retention bound that.
- Applying needs `SERVICE_CHANGE_CONFIG` and `SERVICE_START` on the service, which `SYSTEM` has. Run by hand from a terminal, the binary isn't under the SCM and never gets that far.
