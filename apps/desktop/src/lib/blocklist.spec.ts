// SPDX-License-Identifier: MIT OR Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

import type { Blocklist } from "@/services/types";

import {
  LIST_COLORS,
  MAX_ID_BYTES,
  appsOf,
  editErrorKey,
  emptyList,
  nameProblem,
  newListColor,
  newListId,
  renamed,
  sitesOf,
  utf8Length,
  withApps,
  withBreaks,
  withException,
  withSite,
  withoutException,
  withoutTarget,
} from "./blocklist";

const WORK: Blocklist = {
  id: "work",
  name: "Work",
  color: "#3366ff",
  targets: [
    { kind: "site", pattern: "youtube.com" },
    { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
    { kind: "site", pattern: "*.twitch.tv" },
  ],
  exceptions: ["kids.twitch.tv", "music.youtube.com"],
  block_during_breaks: false,
};

/** WORK as it was, to check that no edit changes the list it is given. */
const ORIGINAL = structuredClone(WORK);

afterEach(() => {
  expect(WORK).toEqual(ORIGINAL);
  vi.unstubAllGlobals();
});

describe("reading a list", () => {
  it("splits the targets into sites and apps, in order", () => {
    expect(sitesOf(WORK).map((site) => site.pattern)).toEqual([
      "youtube.com",
      "*.twitch.tv",
    ]);
    expect(appsOf(WORK).map((app) => app.name)).toEqual(["Discord"]);
  });
});

describe("editing a list", () => {
  it("adds application targets at the end, in order, as copies", () => {
    const steam = {
      kind: "app" as const,
      name: "Steam",
      ids: { windows_exe: "steam.exe", windows_path: "C:\\Steam\\steam.exe" },
    };
    const jot = {
      kind: "app" as const,
      name: "Jot",
      ids: { windows_exe: "jot.exe" },
    };
    const edited = withApps(WORK, [steam, jot]);
    expect(edited.targets).toEqual([...WORK.targets, steam, jot]);
    expect(edited.targets[3]).not.toBe(steam);
    expect(edited.targets[3]?.kind === "app" && edited.targets[3].ids).not.toBe(
      steam.ids,
    );
    expect(withApps(WORK, [])).toEqual(WORK);
  });

  it("creates an empty list from a summary", () => {
    expect(emptyList({ id: "a", name: "Reading", color: "#E5484D" })).toEqual({
      id: "a",
      name: "Reading",
      color: "#E5484D",
      targets: [],
      exceptions: [],
      block_during_breaks: false,
    });
  });

  it("changes only what each edit is for", () => {
    expect(renamed(WORK, "Deep work")).toEqual({ ...WORK, name: "Deep work" });
    expect(withSite(WORK, "reddit.com")).toEqual({
      ...WORK,
      targets: [...WORK.targets, { kind: "site", pattern: "reddit.com" }],
    });
    expect(withoutTarget(WORK, WORK.targets[1])).toEqual({
      ...WORK,
      targets: [WORK.targets[0], WORK.targets[2]],
    });
    expect(withException(WORK, "a.twitch.tv").exceptions).toEqual([
      "kids.twitch.tv",
      "music.youtube.com",
      "a.twitch.tv",
    ]);
    expect(withoutException(WORK, 0).exceptions).toEqual(["music.youtube.com"]);
    expect(withBreaks(WORK, true)).toEqual({
      ...WORK,
      block_during_breaks: true,
    });
  });

  it("leaves the list as it is when the target isn't in it", () => {
    expect(
      withoutTarget(WORK, { kind: "site", pattern: "youtube.com" }),
    ).toEqual(WORK);
  });

  it("never shares arrays or identifiers with the list it was given", () => {
    const copy = withBreaks(WORK, false);
    expect(copy.targets).not.toBe(WORK.targets);
    expect(copy.exceptions).not.toBe(WORK.exceptions);
    const app = copy.targets[1];
    expect(app.kind === "app" && app.ids).not.toBe(
      WORK.targets[1].kind === "app" && WORK.targets[1].ids,
    );
  });
});

describe("newListId", () => {
  it("is a UUID no other list has", () => {
    const ids = ["a", "b", "c"];
    const drawn = ["a", "b", "d"];
    expect(newListId(["a", "b"], () => drawn.shift() ?? "")).toBe("d");
    const id = newListId(ids);
    expect(id).toMatch(
      /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
    );
    expect(utf8Length(id)).toBeLessThanOrEqual(MAX_ID_BYTES);
  });

  it("builds a UUID from random bytes without randomUUID", () => {
    vi.stubGlobal("crypto", {
      getRandomValues: (bytes: Uint8Array) => bytes.fill(0xff),
    });
    expect(newListId([])).toBe("ffffffff-ffff-4fff-bfff-ffffffffffff");
  });

  it("gives up rather than loop when every id it draws is taken", () => {
    expect(() => newListId(["x"], () => "x")).toThrow();
  });
});

describe("nameProblem", () => {
  it("accepts a name the service accepts, once trimmed", () => {
    expect(nameProblem("  Deep work ")).toBeNull();
    expect(nameProblem("é".repeat(128))).toBeNull();
  });

  it("names what is wrong", () => {
    expect(nameProblem("   ")).toBe("empty");
    expect(nameProblem("é".repeat(129))).toBe("tooLong");
    expect(nameProblem("Deep\nwork")).toBe("invalid");
  });
});

describe("newListColor", () => {
  it("picks the first palette color no list uses, in any case", () => {
    expect(newListColor([])).toBe(LIST_COLORS[0]);
    expect(newListColor([LIST_COLORS[0].toLowerCase()])).toBe(LIST_COLORS[1]);
  });

  it("goes round the palette once every color is used", () => {
    expect(newListColor([...LIST_COLORS, "#000000"])).toBe(LIST_COLORS[1]);
  });
});

describe("editErrorKey", () => {
  it.each([
    [{ code: "strict_session_locked", reason: "until_timer_ends" }, "locked"],
    [{ code: "service_unavailable" }, "serviceUnavailable"],
    [{ code: "not_found" }, "notFound"],
    [{ code: "validation", kind: "not_a_site_pattern" }, "notASitePattern"],
    [{ code: "validation", kind: "too_many" }, "tooMany"],
    [{ code: "validation", kind: "too_long" }, "tooLong"],
    [{ code: "validation", kind: "not_a_color" }, "refused"],
    [{ code: "internal" }, "other"],
    [new Error("boom"), "other"],
    [null, "other"],
    ["text", "other"],
  ])("maps %j to %s", (error, key) => {
    expect(editErrorKey(error)).toBe(key);
  });
});
