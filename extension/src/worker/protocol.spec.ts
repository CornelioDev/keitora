// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  MAX_EXCEPTIONS,
  MAX_TARGETS,
  parseBlocklist,
  parseBlocklistPage,
  parseFrame,
  parseServiceState,
  parseWholeBlocklist,
  request,
} from "./protocol";

const FOCUS = {
  phase: "focus",
  cycle: 2,
  remaining_ms: 872_000,
  paused: false,
  lock: { kind: "until_timer_ends" },
  blocklist_id: "work",
  preset: { focus_min: 25, short_break_min: 5, long_break_min: 15, cycles: 4 },
  started_at_unix_ms: 1_000,
  session_remaining_ms: 3_000_000,
};

describe("request", () => {
  it("builds a version 1 request envelope", () => {
    expect(request("req-1", { type: "get_blocklist", id: "work" })).toEqual({
      v: 1,
      id: "req-1",
      kind: "request",
      payload: { type: "get_blocklist", id: "work" },
    });
  });
});

describe("parseFrame", () => {
  it("reads a response and an event", () => {
    const payload = { type: "subscribed" };
    expect(parseFrame({ v: 1, id: "a", kind: "response", payload })).toEqual({
      kind: "response",
      id: "a",
      payload,
    });
    expect(parseFrame({ v: 1, id: "e", kind: "event", payload })).toEqual({
      kind: "event",
      payload,
    });
  });

  it.each([
    [{ v: 1, id: "a", kind: "request", payload: { type: "get_state" } }],
    [{ v: 1, kind: "response", payload: { type: "ok" } }],
    [{ v: 1, id: 7, kind: "response", payload: { type: "ok" } }],
    [{ v: 1, id: "a", kind: "response", payload: [] }],
    [{ v: 1, id: "a", kind: "response", payload: { type: 1 } }],
    [{ v: 2, id: "a", kind: "response", payload: { type: "ok" } }],
    [[]],
    [undefined],
  ])("refuses %j", (frame) => {
    expect(parseFrame(frame)).toBe(null);
  });
});

describe("parseServiceState", () => {
  it("reads a session", () => {
    expect(parseServiceState(FOCUS)).toEqual({
      phase: "focus",
      cycle: 2,
      remainingMs: 872_000,
      paused: false,
      lockKind: "until_timer_ends",
      blocklistId: "work",
      cycles: 4,
      sessionRemainingMs: 3_000_000,
    });
  });

  it("reads absent preset and session times as unknown", () => {
    const old: Record<string, unknown> = { ...FOCUS };
    delete old.preset;
    delete old.started_at_unix_ms;
    delete old.session_remaining_ms;

    expect(parseServiceState(old)).toMatchObject({
      cycles: null,
      sessionRemainingMs: null,
    });
  });

  it.each([
    ["a fractional cycle", { cycle: 1.5 }],
    ["a lock without a kind", { lock: { len: 3 } }],
    ["a lock that is text", { lock: "none" }],
    ["a blocklist id with a slash", { blocklist_id: "../work" }],
    ["a blocklist id of 65 characters", { blocklist_id: "a".repeat(65) }],
    ["a preset that is text", { preset: "default" }],
    ["a preset without cycles", { preset: { focus_min: 25 } }],
    ["a start written as text", { started_at_unix_ms: "1000" }],
    ["a negative session time", { session_remaining_ms: -5 }],
  ])("refuses %s", (_label, change) => {
    expect(parseServiceState({ ...FOCUS, ...change })).toBe(null);
  });
});

describe("parseBlocklist", () => {
  const list = {
    id: "work",
    name: "Work",
    color: "#e5484d",
    targets: [
      { kind: "site", pattern: "reddit.com" },
      { kind: "app", name: "Steam", ids: { windows_exe: "steam.exe" } },
      { kind: "site", pattern: 42 },
      "youtube.com",
      { kind: "site", pattern: "news.example" },
    ],
    exceptions: [],
    block_during_breaks: true,
  };

  it("keeps the patterns of its site targets only", () => {
    expect(parseBlocklist(list, "work")).toEqual({
      id: "work",
      sitePatterns: ["reddit.com", "news.example"],
      exceptions: [],
      blockDuringBreaks: true,
    });
  });

  it("refuses another list than the one asked for", () => {
    expect(parseBlocklist(list, "play")).toBe(null);
  });

  it("accepts the core's maximum of targets and no more", () => {
    const targets = (count: number) =>
      Array.from({ length: count }, () => ({ kind: "site", pattern: "a.b" }));

    expect(
      parseBlocklist({ ...list, targets: targets(MAX_TARGETS) }, "work"),
    ).not.toBe(null);
    expect(
      parseBlocklist({ ...list, targets: targets(MAX_TARGETS + 1) }, "work"),
    ).toBe(null);
  });

  it("keeps the exceptions that are text of at most 512 bytes", () => {
    const longest = `a.example/${"é".repeat(251)}`;
    expect(new TextEncoder().encode(longest).length).toBe(512);

    expect(
      parseBlocklist(
        {
          ...list,
          exceptions: ["old.reddit.com", 7, null, longest, `${longest}x`],
        },
        "work",
      )?.exceptions,
    ).toEqual(["old.reddit.com", longest]);
  });

  it("refuses exceptions that are missing, not a list or too many", () => {
    const many = (count: number) =>
      Array.from({ length: count }, () => "a.example");

    expect(parseBlocklist({ ...list, exceptions: undefined }, "work")).toBe(
      null,
    );
    expect(parseBlocklist({ ...list, exceptions: "a.example" }, "work")).toBe(
      null,
    );
    expect(
      parseBlocklist({ ...list, exceptions: many(MAX_EXCEPTIONS) }, "work"),
    ).not.toBe(null);
    expect(
      parseBlocklist({ ...list, exceptions: many(MAX_EXCEPTIONS + 1) }, "work"),
    ).toBe(null);
  });
});

describe("parseWholeBlocklist", () => {
  const site = { kind: "site", pattern: "reddit.com" };
  const app = { kind: "app", name: "Steam", ids: {} };

  function parse(targets: unknown[], exceptions: unknown[] = []) {
    return parseWholeBlocklist(
      { id: "work", targets, exceptions, block_during_breaks: false },
      "work",
    );
  }

  it("counts every target, apps included", () => {
    expect(parse([site, app, app], ["open.example"])).toMatchObject({
      sitePatterns: ["reddit.com"],
      exceptions: ["open.example"],
      targetCount: 3,
    });
  });

  it.each<[string, unknown[], unknown[]]>([
    ["a target of an unknown kind", [site, { kind: "category" }], []],
    ["a site with no text", [{ kind: "site", pattern: 7 }], []],
    ["an exception that is not text", [site], [7]],
    ["an exception that is too long", [site], ["a".repeat(513)]],
  ])("refuses a list it can't read whole: %s", (_, targets, exceptions) => {
    expect(parse(targets, exceptions)).toBe(null);
  });
});

describe("parseBlocklistPage", () => {
  const items = [{ id: "work", name: "<b>Work</b>", color: "#336699" }];

  it("reads the ids, the names as they are and the next page", () => {
    expect(
      parseBlocklistPage({ type: "blocklists", items, next_offset: 100 }),
    ).toEqual({
      items: [{ id: "work", name: "<b>Work</b>" }],
      nextOffset: 100,
    });
    expect(
      parseBlocklistPage({ type: "blocklists", items, next_offset: null }),
    ).toMatchObject({ nextOffset: null });
  });

  it.each<[string, Record<string, unknown>]>([
    ["an id that is not one", { items: [{ id: "../x", name: "Work" }] }],
    ["a name that is not text", { items: [{ id: "work", name: 7 }] }],
    ["an item that is not one", { items: [null] }],
    ["a negative next page", { items, next_offset: -1 }],
    ["a next page that is not a number", { items, next_offset: "100" }],
  ])("refuses the whole page over %s", (_, fields) => {
    expect(parseBlocklistPage({ type: "blocklists", ...fields })).toBe(null);
  });
});
