// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.1, frontend half: the TypeScript bindings that
// `tauri-specta` generates from the Rust commands and the protocol types of
// `keitora-ipc`, committed at `src/services/bindings.ts`. The Rust half
// (`src-tauri/tests/acceptance_t3_1.rs`) checks what the commands do, and
// that the committed bindings are exactly what the Rust code generates.
//
// The type checks below are enforced by `pnpm typecheck` (`vue-tsc --build`
// includes tests/, tsconfig.test.json); at run time they are inert, and the
// run-time checks use a mocked `invoke` and `listen`.
//
//  - AC-11a the generated `commands` are exactly the protocol's requests but
//    `Subscribe` and `ReportExtension` (ADR-0016's twelve, plus
//    `list_installed_apps`, `get_history`, `get_block_events`, T-4.6's
//    `get_extension_status` and T-6.18's `list_apps_to_close`), plus the
//    local commands, which send nothing to the service: `pickExecutable` → `pick_executable`
//    (T-3.8: the native open-file dialog), `setTrayTexts` →
//    `set_tray_texts` (T-3.11: the tray's texts in the interface's
//    language), `setNotificationTexts` → `set_notification_texts`
//    (T-3.12: the notifications' texts, and since T-6.15 the alarm),
//    `playAlarm` → `play_alarm` (T-6.15: plays an alarm in Settings), and
//    `getLaunchAtLogin` → `get_launch_at_login` and `setLaunchAtLogin` →
//    `set_launch_at_login` (T-3.13: whether Windows starts the app at
//    login), and nothing else: no command takes a time, a clock, a pipe name
//    or a raw frame. Amended in T-3.8, T-3.11, T-3.12, T-3.13 and
//    T-6.15, which added the local commands, and in T-4.6 and T-6.18.
//    Amended in T-6.20: `openReleasesPage` → `open_releases_page`, which
//    opens the project's releases page and takes no argument.
//      the_generated_commands_are_the_protocol_requests_and_the_local_commands
//  - AC-11b each generated command invokes the snake_case Tauri command with
//    the camelCase arguments of ADR-0016, in the request's field order
//      each_generated_command_invokes_its_tauri_command_with_camelcase_arguments
//  - AC-11c the generated event listens to `service-event`
//      the_generated_service_event_listens_to_service_event
//  - AC-11d the generated types accept the JSON the protocol really carries
//    (locks tagged by `kind`, targets as sites or apps, optional app ids,
//    nullable state fields, flat events) and reject shapes it never carries
//      the_generated_types_describe_the_wire_json
//  - AC-11e the frontend's types (`services/types.ts`) are the generated ones,
//    so there is one definition of every message (docs/ui-stack.md); the one
//    exception is `Blocklist`, whose hand-written `Target` stays loose until
//    T-3.7 (T-3.2's tests rely on it) but must accept every generated
//    blocklist. Its `ServiceError` knows the client's own codes,
//    `service_unavailable` and `service_untrusted`
//      the_frontend_types_are_the_generated_ones

import { beforeEach, describe, expect, expectTypeOf, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(
    async (
      command: string,
      args?: Record<string, unknown>,
    ): Promise<unknown> => {
      void command;
      void args;
      return null;
    },
  ),
  listen: vi.fn(async (event: string, handler: unknown) => {
    void event;
    void handler;
    return () => {};
  }),
}));

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: tauri.invoke,
}));
vi.mock("@tauri-apps/api/event", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/event")>()),
  listen: tauri.listen,
}));

import { commands, events } from "@/services/bindings";
import type * as Types from "@/services/types";

// ---------------------------------------------------------------------------
// Types read off the generated commands. tauri-specta can wrap results in
// `{ status: "ok", data } | { status: "error", error }` or throw instead;
// `Data` gives the data either way.
// ---------------------------------------------------------------------------

type Commands = typeof commands;
type Resolved<K extends keyof Commands> = Commands[K] extends (
  ...args: never[]
) => Promise<infer R>
  ? R
  : never;
type Unwrap<R> = R extends { status: "ok"; data: infer D }
  ? D
  : R extends { status: "error"; error: unknown }
    ? never
    : R;
type Data<K extends keyof Commands> = Unwrap<Resolved<K>>;
type Arg<K extends keyof Commands, N extends number> = Commands[K] extends (
  ...args: infer P
) => unknown
  ? P[N]
  : never;
type ServiceEventListener = Parameters<typeof events.serviceEvent.listen>[0];
type ServiceEventPayload = Parameters<ServiceEventListener>[0]["payload"];

type LockArg = Arg<"startSession", 2>;
type PresetArg = Arg<"startSession", 1>;
type BlocklistArg = Arg<"upsertBlocklist", 0>;
type StateData = Data<"getState">;

// ---------------------------------------------------------------------------
// The JSON of the protocol (docs/architecture.md), as the generated types
// must describe it.
// ---------------------------------------------------------------------------

const PRESET = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
} satisfies PresetArg;

const NO_LOCK = { kind: "none" } satisfies LockArg;
const STRICT_LOCK = { kind: "until_timer_ends" } satisfies LockArg;
const TEXT_LOCK = { kind: "random_text", len: 8 } satisfies LockArg;

const PAGE = { offset: 0, limit: 50 } satisfies Arg<"listBlocklists", 0>;

const BLOCKLIST = {
  id: "work",
  name: "Work",
  color: "#3366ff",
  targets: [
    { kind: "site", pattern: "youtube.com" },
    { kind: "app", name: "Steam", ids: { windows_exe: "steam.exe" } },
    {
      kind: "app",
      name: "Notes",
      ids: { windows_path: "C:\\Tools\\notes.exe" },
    },
  ],
  exceptions: ["youtube.com/feed/subscriptions"],
  block_during_breaks: false,
} satisfies BlocklistArg;

const SETTINGS = { default_preset: PRESET } satisfies Arg<"updateSettings", 0>;

/** The tray's texts (T-3.11), as the English interface sends them. */
const TRAY_TEXTS = {
  open: "Open Keitora",
  stop: "Stop session",
  quit: "Quit Keitora",
  focus: "Focus",
  short_break: "Short break",
  long_break: "Long break",
  tooltip: "Keitora: {phase} · {time}",
  tooltip_paused: "Keitora: {phase} · {time} (paused)",
  tooltip_idle: "Keitora: no session",
} satisfies Arg<"setTrayTexts", 0>;

/** The notifications' texts (T-3.12), as the English interface sends them. */
const NOTIFICATION_TEXTS = {
  focus_title: "Time to focus",
  focus_body: "Your break is over.",
  short_break_title: "Short break",
  short_break_body: "Step away for a few minutes.",
  long_break_title: "Long break",
  long_break_body: "Take a longer rest.",
  session_complete_title: "Session complete",
  session_complete_body: "Well done: every phase ran to its end.",
  app_blocked_title: "App blocked",
  app_blocked_body: "{app} was closed: it's blocked during this session.",
} satisfies Arg<"setNotificationTexts", 0>;

const ALARM = "bell" satisfies Arg<"setNotificationTexts", 1>;

/** Launch at login (T-3.13), as the Settings switch sends it. */
const LAUNCH_AT_LOGIN = true satisfies Arg<"setLaunchAtLogin", 0>;

const FOCUS_STATE = {
  phase: "focus",
  cycle: 1,
  remaining_ms: 1_500_000,
  paused: false,
  lock: { kind: "until_timer_ends" },
  blocklist_id: "work",
  // Added by T-3.4a (t3-4a-session-state.spec.ts).
  preset: PRESET,
  started_at_unix_ms: 1_800_000_000_000,
  session_remaining_ms: 7_800_000,
} satisfies StateData;

const IDLE_STATE = {
  phase: "idle",
  cycle: 0,
  remaining_ms: 0,
  paused: false,
  lock: null,
  blocklist_id: null,
  preset: null,
  started_at_unix_ms: null,
  session_remaining_ms: null,
} satisfies StateData;

const WIRE_SAMPLES = [
  PRESET,
  NO_LOCK,
  STRICT_LOCK,
  TEXT_LOCK,
  PAGE,
  BLOCKLIST,
  SETTINGS,
  FOCUS_STATE,
  IDLE_STATE,
  "week" satisfies Arg<"getHistory", 0>,
  {
    phase: "short_break",
    cycle: 2,
    remaining_ms: 300_000,
    paused: true,
    lock: { kind: "random_text", len: 12 },
    blocklist_id: "work",
    preset: PRESET,
    started_at_unix_ms: 1_800_000_000_000,
    session_remaining_ms: 4_500_000,
  } satisfies StateData,
  {
    items: [{ id: "work", name: "Work", color: "#3366ff" }],
    next_offset: 1,
  } satisfies Data<"listBlocklists">,
  { items: [], next_offset: null } satisfies Data<"listBlocklists">,
  BLOCKLIST satisfies Data<"getBlocklist">,
  SETTINGS satisfies Data<"getSettings">,
  {
    items: [
      {
        name: "Steam",
        windows_exe: "steam.exe",
        path: "C:\\Program Files (x86)\\Steam\\steam.exe",
        running: true,
      },
      { name: "Notes", windows_exe: null, path: null, running: false },
    ],
    next_offset: null,
  } satisfies Data<"listInstalledApps">,
  {
    items: [
      {
        started_at_unix_ms: 1_765_000_000_000,
        blocklist_id: "work",
        preset: PRESET,
        lock: { kind: "until_timer_ends" },
        outcome: "completed",
        focus_ms: 6_000_000,
      },
    ],
    next_offset: 20,
  } satisfies Data<"getHistory">,
  {
    items: [{ at_unix_ms: 1_765_000_000_000, kind: "app", target: "Steam" }],
    next_offset: null,
  } satisfies Data<"getBlockEvents">,
  null satisfies Data<"startSession">,
  null satisfies Data<"stopSession">,
  null satisfies Data<"upsertBlocklist">,
  { type: "state_changed", state: FOCUS_STATE } satisfies ServiceEventPayload,
  { type: "state_changed", state: IDLE_STATE } satisfies ServiceEventPayload,
  {
    type: "target_blocked",
    event: { at_unix_ms: 1_765_000_000_000, kind: "site", target: "x.com" },
  } satisfies ServiceEventPayload,
  { type: "blocklist_changed", id: "work" } satisfies ServiceEventPayload,
  { type: "session_ended", outcome: "stopped" } satisfies ServiceEventPayload,
];

// Shapes the protocol never carries. Each is a plain value, typed without a
// context, so that the generated types must reject it (an `any` or a loose
// type would let it through and fail `pnpm typecheck` on the unused
// directive).
const OUTER_TAGGED_LOCK = { UntilTimerEnds: null };
const LOCK_WITHOUT_LEN = { kind: "random_text" as const };
const LUNCH_STATE = { ...FOCUS_STATE, phase: "lunch" };
const CLOCK_TEXT_STATE = { ...FOCUS_STATE, remaining_ms: "25:00" };
const URL_TARGETS = { ...BLOCKLIST, targets: [{ kind: "url", pattern: "x" }] };
const PASCAL_EVENT = { type: "StateChanged", state: FOCUS_STATE };

const REJECTED_SAMPLES = [
  // @ts-expect-error -- a lock is tagged by `kind`, not by an outer key
  OUTER_TAGGED_LOCK satisfies LockArg,
  // @ts-expect-error -- a `random_text` lock always has a length
  LOCK_WITHOUT_LEN satisfies LockArg,
  // @ts-expect-error -- a phase is idle, focus, short_break or long_break
  LUNCH_STATE satisfies StateData,
  // @ts-expect-error -- remaining_ms is a number of milliseconds
  CLOCK_TEXT_STATE satisfies StateData,
  // @ts-expect-error -- a target is a site or an app
  URL_TARGETS satisfies BlocklistArg,
  // @ts-expect-error -- an event's type is its snake_case name
  PASCAL_EVENT satisfies ServiceEventPayload,
];

/** Request of the protocol in the bindings → Tauri command it must invoke. */
const PROTOCOL_COMMANDS: Record<string, string> = {
  getState: "get_state",
  startSession: "start_session",
  stopSession: "stop_session",
  pauseSession: "pause_session",
  resumeSession: "resume_session",
  skipBreak: "skip_break",
  listBlocklists: "list_blocklists",
  getBlocklist: "get_blocklist",
  upsertBlocklist: "upsert_blocklist",
  deleteBlocklist: "delete_blocklist",
  getSettings: "get_settings",
  updateSettings: "update_settings",
  listInstalledApps: "list_installed_apps",
  getHistory: "get_history",
  getBlockEvents: "get_block_events",
  getExtensionStatus: "get_extension_status",
  listAppsToClose: "list_apps_to_close",
};

/**
 * The app's own commands, which never reach the service: T-3.8's "Browse
 * for .exe…", which opens the native open-file dialog, T-3.11's
 * `set_tray_texts`, which gives the tray its texts, T-3.12's
 * `set_notification_texts`, which gives the notifications their texts and
 * the alarm, T-6.15's `play_alarm`, which plays an alarm in Settings,
 * T-3.13's `get_launch_at_login` and `set_launch_at_login`, which read and
 * change whether Windows starts the app at login, and T-6.20's
 * `open_releases_page`, which opens the releases page in the browser.
 */
const LOCAL_COMMANDS: Record<string, string> = {
  pickExecutable: "pick_executable",
  setTrayTexts: "set_tray_texts",
  setNotificationTexts: "set_notification_texts",
  playAlarm: "play_alarm",
  getLaunchAtLogin: "get_launch_at_login",
  setLaunchAtLogin: "set_launch_at_login",
  openReleasesPage: "open_releases_page",
};

/** Command name in the bindings → Tauri command it must invoke. */
const COMMANDS: Record<string, string> = {
  ...PROTOCOL_COMMANDS,
  ...LOCAL_COMMANDS,
};

beforeEach(() => {
  tauri.invoke.mockClear();
  tauri.listen.mockClear();
});

describe("generated bindings (T-3.1)", () => {
  it("the_generated_commands_are_the_protocol_requests_and_the_local_commands", () => {
    expect(
      Object.keys(commands).sort(),
      "one command per request of the protocol but Subscribe and ReportExtension, plus pickExecutable, setTrayTexts, setNotificationTexts, playAlarm, getLaunchAtLogin, setLaunchAtLogin and openReleasesPage, and no other",
    ).toEqual(Object.keys(COMMANDS).sort());
  });

  it("each_generated_command_invokes_its_tauri_command_with_camelcase_arguments", async () => {
    const calls: [string, () => Promise<unknown>, Record<string, unknown>][] = [
      ["getState", () => commands.getState(), {}],
      [
        "startSession",
        () => commands.startSession("work", PRESET, STRICT_LOCK),
        { blocklistId: "work", preset: PRESET, lock: STRICT_LOCK },
      ],
      ["stopSession", () => commands.stopSession("x7Kq9"), { text: "x7Kq9" }],
      ["pauseSession", () => commands.pauseSession(), {}],
      ["resumeSession", () => commands.resumeSession(), {}],
      ["skipBreak", () => commands.skipBreak(), {}],
      ["listBlocklists", () => commands.listBlocklists(PAGE), { page: PAGE }],
      ["getBlocklist", () => commands.getBlocklist("work"), { id: "work" }],
      [
        "upsertBlocklist",
        () => commands.upsertBlocklist(BLOCKLIST),
        { blocklist: BLOCKLIST },
      ],
      [
        "deleteBlocklist",
        () => commands.deleteBlocklist("work"),
        { id: "work" },
      ],
      ["getSettings", () => commands.getSettings(), {}],
      [
        "updateSettings",
        () => commands.updateSettings(SETTINGS),
        { settings: SETTINGS },
      ],
      [
        "listInstalledApps",
        () => commands.listInstalledApps(PAGE),
        { page: PAGE },
      ],
      [
        "getHistory",
        () => commands.getHistory("week", PAGE),
        { range: "week", page: PAGE },
      ],
      ["getBlockEvents", () => commands.getBlockEvents(PAGE), { page: PAGE }],
      ["getExtensionStatus", () => commands.getExtensionStatus(), {}],
      [
        "listAppsToClose",
        () => commands.listAppsToClose("work"),
        { blocklistId: "work" },
      ],
      ["pickExecutable", () => commands.pickExecutable(), {}],
      [
        "setTrayTexts",
        () => commands.setTrayTexts(TRAY_TEXTS),
        { texts: TRAY_TEXTS },
      ],
      [
        "setNotificationTexts",
        () => commands.setNotificationTexts(NOTIFICATION_TEXTS, ALARM),
        { texts: NOTIFICATION_TEXTS, alarm: ALARM },
      ],
      ["playAlarm", () => commands.playAlarm(ALARM), { alarm: ALARM }],
      ["getLaunchAtLogin", () => commands.getLaunchAtLogin(), {}],
      [
        "setLaunchAtLogin",
        () => commands.setLaunchAtLogin(LAUNCH_AT_LOGIN),
        { enabled: LAUNCH_AT_LOGIN },
      ],
      ["openReleasesPage", () => commands.openReleasesPage(), {}],
    ];

    for (const [name, call, args] of calls) {
      tauri.invoke.mockClear();
      await call();
      expect(tauri.invoke, `${name} invokes once`).toHaveBeenCalledTimes(1);
      const [command, sent] = tauri.invoke.mock.calls[0] ?? [];
      expect(command, `${name} invokes its Tauri command`).toBe(COMMANDS[name]);
      expect(sent ?? {}, `${name} sends the camelCase arguments`).toEqual(args);
    }

    tauri.invoke.mockClear();
    await commands.stopSession(null);
    expect(
      tauri.invoke.mock.calls[0]?.[1],
      "stopSession(null) sends text: null",
    ).toEqual({ text: null });
  });

  it("the_generated_service_event_listens_to_service_event", async () => {
    const handler = vi.fn();

    await events.serviceEvent.listen(handler);

    expect(tauri.listen).toHaveBeenCalledTimes(1);
    expect(tauri.listen.mock.calls[0]?.[0]).toBe("service-event");
  });

  it("the_generated_types_describe_the_wire_json", () => {
    // The checks are the `satisfies` and `@ts-expect-error` above, enforced
    // by `pnpm typecheck`.
    expect(WIRE_SAMPLES).toHaveLength(26);
    expect(REJECTED_SAMPLES).toHaveLength(6);
  });

  it("the_frontend_types_are_the_generated_ones", () => {
    expectTypeOf<Types.SessionState>().toEqualTypeOf<Data<"getState">>();
    expectTypeOf<Types.Settings>().toEqualTypeOf<Data<"getSettings">>();
    expectTypeOf<Types.Settings>().toEqualTypeOf<Arg<"updateSettings", 0>>();
    expectTypeOf<Types.PomodoroPreset>().toEqualTypeOf<PresetArg>();
    expectTypeOf<Types.LockKind>().toEqualTypeOf<LockArg>();
    expectTypeOf<Types.PageRequest>().toEqualTypeOf<Arg<"listBlocklists", 0>>();
    expectTypeOf<Types.Page<Types.BlocklistSummary>>().toEqualTypeOf<
      Data<"listBlocklists">
    >();
    // `Types.Target` is deliberately loose until the blocklist forms
    // (T-3.7) narrow it, which T-3.2's tests rely on; a generated blocklist
    // must still be one the frontend's type accepts.
    expectTypeOf<Data<"getBlocklist">>().toExtend<Types.Blocklist>();
    expectTypeOf<BlocklistArg>().toExtend<Types.Blocklist>();
    expectTypeOf<Types.ServiceEvent>().toEqualTypeOf<ServiceEventPayload>();

    const clientErrors = [
      { code: "service_unavailable" } satisfies Types.ServiceError,
      { code: "service_untrusted" } satisfies Types.ServiceError,
      {
        code: "strict_session_locked",
        reason: "until_timer_ends",
      } satisfies Types.ServiceError,
    ];
    expect(clientErrors.map((error) => error.code)).toEqual([
      "service_unavailable",
      "service_untrusted",
      "strict_session_locked",
    ]);
  });
});
