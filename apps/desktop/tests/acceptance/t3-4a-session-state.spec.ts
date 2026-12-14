// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4a, frontend half: the generated bindings
// (`src/services/bindings.ts`, written by `tauri-specta` from the desktop
// crate's `wire` module) describe the session state's three new fields, so
// the frontend reads them from generated types, never hand-written ones. The
// Rust half (`src-tauri/tests/acceptance_t3_4a.rs`) checks that the commands
// and events really carry them; T-3.1's
// `committed_bindings_are_what_the_rust_code_generates` that the committed
// bindings aren't stale.
//
// The type checks below are enforced by `pnpm typecheck` (`vue-tsc --build`
// includes tests/); at run time they are inert, and the run-time checks use
// a mocked `invoke` and `listen`.
//
// Decision (QA): the state the frontend receives always has the three keys,
// `null` when the service has none (idle, or a service built before
// T-3.4a), as it does for `lock` and `blocklist_id`. So in the types the
// frontend reads (`getState`'s result, the `state_changed` payload and
// `services/types.ts`'s `SessionState`), they are required, not optional:
//
//   preset: PomodoroPreset | null
//   started_at_unix_ms: number | null      (ms since the Unix epoch)
//   session_remaining_ms: number | null    (ms of active time)
//
//  - AC-B1 `getState`'s result, `services/types.ts`'s `SessionState` and
//    the `state_changed` payload have the three fields with those types
//      the_state_types_have_the_three_new_fields_with_their_types
//  - AC-B2 the three are required, so the frontend never meets an absent
//    one, and they take only those types
//      the_new_fields_are_required_and_typed
//  - AC-B3 the old fields keep their types
//      the_old_fields_keep_their_types
//  - AC-B4 `getState` and the `service-event` listener hand the fields to
//    the frontend unchanged
//      get_state_and_service_events_pass_the_new_fields_through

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
import type { LockKind, Phase, PomodoroPreset } from "@/services/bindings";
import type * as Types from "@/services/types";

// ---------------------------------------------------------------------------
// Types read off the generated bindings (as in t3-1-bindings.spec.ts).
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
type StateData = Unwrap<Resolved<"getState">>;
type ServiceEventListener = Parameters<typeof events.serviceEvent.listen>[0];
type ServiceEventPayload = Parameters<ServiceEventListener>[0]["payload"];
type StateChangedState = Extract<
  ServiceEventPayload,
  { type: "state_changed" }
>["state"];

/** `true` if `K` may be left out of `T`. */
type IsOptional<T, K extends keyof T> = Omit<T, K> extends T ? true : false;

// ---------------------------------------------------------------------------
// The JSON the service sends (crates/keitora-ipc/tests/acceptance_t3_4a.rs).
// ---------------------------------------------------------------------------

const PRESET = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
} satisfies PomodoroPreset;

/** A strict session, 20 minutes into the focus of its second cycle of four. */
const SESSION_STATE = {
  phase: "focus",
  cycle: 2,
  remaining_ms: 1_200_000,
  paused: false,
  lock: { kind: "until_timer_ends" },
  blocklist_id: "work",
  preset: PRESET,
  started_at_unix_ms: 1_800_000_000_000,
  session_remaining_ms: 5_700_000,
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

// Shapes the frontend must never be told to expect.
const WITHOUT_PRESET = {
  phase: "idle",
  cycle: 0,
  remaining_ms: 0,
  paused: false,
  lock: null,
  blocklist_id: null,
  started_at_unix_ms: null,
  session_remaining_ms: null,
};
const WITHOUT_START = { ...WITHOUT_PRESET, preset: null };
const WITHOUT_SESSION_REMAINING = {
  ...WITHOUT_PRESET,
  preset: null,
  started_at_unix_ms: null,
};
const PRESET_BY_NAME = { ...SESSION_STATE, preset: "classic" };
const START_AS_TEXT = {
  ...SESSION_STATE,
  started_at_unix_ms: "2027-01-15T08:00:00Z",
};
const SESSION_REMAINING_AS_CLOCK = {
  ...SESSION_STATE,
  session_remaining_ms: "1:35:00",
};

const REJECTED_SAMPLES = [
  // @ts-expect-error -- `preset` is always there, null when idle
  WITHOUT_PRESET satisfies StateData,
  // @ts-expect-error -- `started_at_unix_ms` is always there, null when idle
  WITHOUT_START satisfies StateData,
  // @ts-expect-error -- `session_remaining_ms` is always there, null when idle
  WITHOUT_SESSION_REMAINING satisfies StateData,
  // @ts-expect-error -- the preset is the preset object, not a name
  PRESET_BY_NAME satisfies StateData,
  // @ts-expect-error -- the start is milliseconds since the Unix epoch
  START_AS_TEXT satisfies StateData,
  // @ts-expect-error -- the remaining session time is milliseconds
  SESSION_REMAINING_AS_CLOCK satisfies StateData,
];

beforeEach(() => {
  tauri.invoke.mockReset();
  tauri.listen.mockReset();
  tauri.listen.mockImplementation(async () => () => {});
});

describe("T-3.4a: the session state's preset, start and remaining session time in the bindings", () => {
  it("the_state_types_have_the_three_new_fields_with_their_types", () => {
    expectTypeOf<StateData["preset"]>().toEqualTypeOf<PomodoroPreset | null>();
    expectTypeOf<StateData["started_at_unix_ms"]>().toEqualTypeOf<
      number | null
    >();
    expectTypeOf<StateData["session_remaining_ms"]>().toEqualTypeOf<
      number | null
    >();

    expectTypeOf<
      Types.SessionState["preset"]
    >().toEqualTypeOf<PomodoroPreset | null>();
    expectTypeOf<Types.SessionState["started_at_unix_ms"]>().toEqualTypeOf<
      number | null
    >();
    expectTypeOf<Types.SessionState["session_remaining_ms"]>().toEqualTypeOf<
      number | null
    >();

    expectTypeOf<
      StateChangedState["preset"]
    >().toEqualTypeOf<PomodoroPreset | null>();
    expectTypeOf<StateChangedState["started_at_unix_ms"]>().toEqualTypeOf<
      number | null
    >();
    expectTypeOf<StateChangedState["session_remaining_ms"]>().toEqualTypeOf<
      number | null
    >();
  });

  it("the_new_fields_are_required_and_typed", () => {
    expectTypeOf<IsOptional<StateData, "preset">>().toEqualTypeOf<false>();
    expectTypeOf<
      IsOptional<StateData, "started_at_unix_ms">
    >().toEqualTypeOf<false>();
    expectTypeOf<
      IsOptional<StateData, "session_remaining_ms">
    >().toEqualTypeOf<false>();
    expectTypeOf<
      IsOptional<StateChangedState, "preset">
    >().toEqualTypeOf<false>();
    expectTypeOf<
      IsOptional<StateChangedState, "started_at_unix_ms">
    >().toEqualTypeOf<false>();
    expectTypeOf<
      IsOptional<StateChangedState, "session_remaining_ms">
    >().toEqualTypeOf<false>();

    // Both a session's state and an idle one are states.
    expect([SESSION_STATE, IDLE_STATE]).toHaveLength(2);
    // The rejected shapes exist only for the type checks above.
    expect(REJECTED_SAMPLES).toHaveLength(6);
  });

  it("the_old_fields_keep_their_types", () => {
    expectTypeOf<StateData["phase"]>().toEqualTypeOf<Phase>();
    expectTypeOf<StateData["cycle"]>().toEqualTypeOf<number>();
    expectTypeOf<StateData["remaining_ms"]>().toEqualTypeOf<number>();
    expectTypeOf<StateData["paused"]>().toEqualTypeOf<boolean>();
    expectTypeOf<StateData["lock"]>().toEqualTypeOf<LockKind | null>();
    expectTypeOf<StateData["blocklist_id"]>().toEqualTypeOf<string | null>();
  });

  it("get_state_and_service_events_pass_the_new_fields_through", async () => {
    tauri.invoke.mockResolvedValueOnce(SESSION_STATE);
    const state = await commands.getState();
    expect(state).toEqual(SESSION_STATE);

    const received: unknown[] = [];
    await events.serviceEvent.listen((event) => {
      received.push(event.payload);
    });
    const forward = tauri.listen.mock.calls[0]?.[1] as
      | ((event: { event: string; id: number; payload: unknown }) => void)
      | undefined;
    expect(forward).toBeTypeOf("function");
    for (const payload of [
      { type: "state_changed", state: SESSION_STATE },
      { type: "state_changed", state: IDLE_STATE },
    ]) {
      forward?.({ event: "service-event", id: 1, payload });
    }
    expect(received).toEqual([
      { type: "state_changed", state: SESSION_STATE },
      { type: "state_changed", state: IDLE_STATE },
    ]);
  });
});
