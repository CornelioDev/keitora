// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.3, "Path rules and exceptions in the extension,
// validated against the shared fixture from T-1.4" (docs/roadmap.md). Test
// depth: critical (extension blocking, docs/workflow.md).
//
// The worker keeps enforcing a blocklist with dynamic `declarativeNetRequest`
// rules (T-4.2, ADR-0027); the tests judge what the browser would do with a
// request under them (support/t4-2-dnr.ts), never the rules' shape. The
// manifest's permissions stay those of T-4.2 (t4-2-manifest.spec.ts). The
// meaning of a pattern is keitora-core's (crates/keitora-core/src/site.rs),
// as the shared fixture pins it.
//
// The criteria, as the orchestrator set them for this task:
//
//   AC-1 A site target with a path blocks only that path and what is below
//        it, on its host and the host's subdomains (an IP address: only
//        itself), for pages and frames, and the block page names only the
//        host. Paths as the fixture reads them: letter case ignored, `.` and
//        `..` resolved, percent-encoded unreserved characters decoded, a
//        trailing `/` ignored, `/` alone the whole site, lenient readings
//        (this file, and the fixture).
//   AC-2 Exceptions, with or without a path, take precedence over every
//        target and never block on their own; a path exception does not
//        apply to an ambiguous path; an exception the matcher cannot use
//        exempts nothing. They come from the host, so they are checked like
//        targets: a list whose exceptions are missing, not a list or more
//        than keitora-core's 200 is refused whole (the rules in place stay),
//        and an exception that is not text or is over 512 bytes is skipped
//        (this file, and the fixture).
//   AC-3 Every case of the shared fixture that a browser request can carry
//        gives the fixture's decision; the others are listed with the reason
//        (t4-3-fixture.spec.ts).
//   AC-4 A large list still applies, within Chrome's limits: 5,000 dynamic
//        rules, 1,000 regex rules, and the size of one regex (this file).
//   AC-5 Carried over from the T-4.2 review: a failed `updateDynamicRules` is
//        retried; `object` requests are redirected too; the block page's
//        channel answers only senders whose `url` is in the extension's own
//        origin; the blocklist read's backoff starts again for a newly named
//        list (t4-3-carryovers.spec.ts).
//
// Added in the second round (2026-12-21), after the security review found
// pages that no request rule sees (ADR-0027 planned a navigation listener):
//
//   AC-6 The worker also judges every top-frame navigation it is told of
//        (`webNavigation`: a committed page, `history.pushState`, a
//        fragment change) with keitora-core's rules for the list it
//        enforces, and sends a tab whose address that list blocks to the
//        block page, naming only the host; frames stay with the rules. It
//        does so exactly while it enforces a list with rules, keeping the
//        last one when the service is out of reach (t4-3-navigation.spec.ts,
//        and the fixture). The manifest adds `webNavigation` only
//        (t4-2-manifest.spec.ts).
//   AC-7 Round-2 fixes, pinned as fixture cases: a fragment never hides or
//        fakes a path; an exception for the path `/` does not apply to
//        `//…`; `..` followed by an encoded byte other than `%2F` or `%5C`
//        does not climb out. And a browser whose
//        `declarativeNetRequest.isRegexSupported` is missing or throws still
//        gets the rules for whole hosts, a path target then blocking its
//        whole host (this file).
//
// This file covers AC-1, AC-2, AC-4 and part of AC-7:
//
//  - AC-1
//      a_path_target_blocks_its_path_and_below_and_names_only_the_host
//      several_path_targets_on_one_host_each_block_their_own_path
//      a_host_target_blocks_the_whole_host_next_to_a_path_target_for_it
//      a_path_on_an_ip_address_blocks_that_path_in_every_form_of_the_address
//      a_path_with_letters_outside_ascii_matches_its_percent_encoded_form
//      characters_special_in_regular_expressions_are_literal_in_a_path
//  - AC-2
//      an_exception_applies_to_frames_as_well_as_pages
//      a_blocked_site_framed_inside_an_excepted_page_stays_blocked
//      changing_the_exceptions_applies_without_a_moment_unblocked
//      a_list_whose_exceptions_do_not_validate_is_refused_whole (three lists)
//      an_exception_that_is_not_text_or_too_long_exempts_nothing
//  - AC-4
//      applies_500_targets_and_200_exceptions_mostly_with_paths
//  - AC-7
//      still_blocks_when_regexes_cannot_be_checked (missing, throwing)

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  expectBlocked,
  expectNotBlocked,
  expectTabBlocked,
  launchBlocking,
  settle,
  type ServiceBlocklist,
} from "./support/t4-2-worker";

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** Starts the worker in a focus on a list of these sites. */
async function blocking(
  patterns: string[],
  overrides: Partial<ServiceBlocklist> = {},
): Promise<void> {
  await launchBlocking(chrome, blocklist("work", patterns, overrides));
}

/**
 * A pattern of exactly `bytes` ASCII bytes: `host`, then a path of short
 * segments.
 */
function patternOfLength(host: string, bytes: number): string {
  const path = "/abcdefghi".repeat(60).slice(0, bytes - host.length);
  const pattern = path.endsWith("/")
    ? `${host}${path.slice(0, -1)}z`
    : `${host}${path}`;
  expect(new TextEncoder().encode(pattern).length).toBe(bytes);
  return pattern;
}

describe("path targets", () => {
  it("a_path_target_blocks_its_path_and_below_and_names_only_the_host", async () => {
    await blocking(["youtube.com/shorts"]);

    for (const type of ["main_frame", "sub_frame"] as const) {
      expectBlocked(chrome, "https://youtube.com/shorts", type);
      expectBlocked(chrome, "https://www.youtube.com/shorts/abc?x=1", type);
      expectNotBlocked(chrome, "https://youtube.com/", type);
      expectNotBlocked(chrome, "https://youtube.com/watch?v=shorts", type);
      expectNotBlocked(chrome, "https://youtube.com/shortsfoo", type);
    }
    // The block page gets the scheme and the host, never the path or query.
    const verdict = chrome.verdict(
      "https://www.youtube.com/shorts/secret-id?t=secret-time",
    );
    expect(verdict.kind).toBe("redirect");
    expect(JSON.stringify(verdict)).not.toMatch(/shorts|secret/);
  });

  it("several_path_targets_on_one_host_each_block_their_own_path", async () => {
    await blocking([
      "youtube.com/shorts",
      "youtube.com/feed/trending",
      "reddit.com/r/all",
    ]);

    expectBlocked(chrome, "https://youtube.com/shorts/1");
    expectBlocked(chrome, "https://m.youtube.com/feed/trending");
    expectBlocked(chrome, "https://reddit.com/r/all/top");
    expectNotBlocked(chrome, "https://youtube.com/feed");
    expectNotBlocked(chrome, "https://youtube.com/feed/subscriptions");
    expectNotBlocked(chrome, "https://youtube.com/r/all");
    expectNotBlocked(chrome, "https://reddit.com/r/rust");
    expectNotBlocked(chrome, "https://reddit.com/shorts");
  });

  it("a_host_target_blocks_the_whole_host_next_to_a_path_target_for_it", async () => {
    await blocking(["youtube.com/shorts", "youtube.com"]);

    expectBlocked(chrome, "https://youtube.com/shorts/1");
    expectBlocked(chrome, "https://youtube.com/watch?v=1");
    expectBlocked(chrome, "https://youtube.com/");
  });

  it("a_path_on_an_ip_address_blocks_that_path_in_every_form_of_the_address", async () => {
    await blocking(["127.0.0.1/admin", "[::1]/admin"]);

    expectBlocked(chrome, "http://127.0.0.1:8080/admin/users");
    expectBlocked(chrome, "http://2130706433/admin");
    expectBlocked(chrome, "http://[::ffff:7f00:1]/admin");
    expectBlocked(chrome, "http://[0:0:0:0:0:0:0:1]/admin/");
    expectNotBlocked(chrome, "http://127.0.0.1/");
    expectNotBlocked(chrome, "http://127.0.0.1/administrator");
    expectNotBlocked(chrome, "http://127.0.0.2/admin");
    expectNotBlocked(chrome, "http://[::1]/");
  });

  it("a_path_with_letters_outside_ascii_matches_its_percent_encoded_form", async () => {
    await blocking(["wikipedia.org/wiki/Café"]);

    expectBlocked(chrome, "https://es.wikipedia.org/wiki/Café");
    expectBlocked(chrome, "https://wikipedia.org/wiki/Caf%C3%A9/historia");
    expectBlocked(chrome, "https://wikipedia.org/wiki/caf%c3%a9");
    expectNotBlocked(chrome, "https://wikipedia.org/wiki/Cafe");
    expectNotBlocked(chrome, "https://wikipedia.org/wiki/Caf%C3%A9s");
  });

  it("characters_special_in_regular_expressions_are_literal_in_a_path", async () => {
    await blocking([
      "example.com/c++",
      "example.org/v1.0",
      "example.net/q(a|b)",
    ]);

    expectBlocked(chrome, "https://example.com/c++/x");
    expectBlocked(chrome, "https://example.org/v1.0");
    expectBlocked(chrome, "https://example.net/q(a|b)/z");
    expectNotBlocked(chrome, "https://example.com/c");
    expectNotBlocked(chrome, "https://example.com/ccc");
    expectNotBlocked(chrome, "https://example.org/v1x0");
    expectNotBlocked(chrome, "https://example.net/qa");
    expectNotBlocked(chrome, "https://example.net/qb");
  });
});

describe("exceptions", () => {
  it("an_exception_applies_to_frames_as_well_as_pages", async () => {
    await blocking(["youtube.com"], {
      exceptions: ["youtube.com/feed", "music.youtube.com"],
    });

    for (const type of ["main_frame", "sub_frame"] as const) {
      expectNotBlocked(chrome, "https://youtube.com/feed/library", type);
      expectNotBlocked(chrome, "https://music.youtube.com/watch?v=1", type);
      expectBlocked(chrome, "https://youtube.com/shorts/1", type);
      expectBlocked(chrome, "https://www.youtube.com/", type);
    }
  });

  it("a_blocked_site_framed_inside_an_excepted_page_stays_blocked", async () => {
    await blocking(["reddit.com", "youtube.com"], {
      exceptions: ["youtube.com/feed"],
    });
    const page = "https://youtube.com/feed/library";

    expectNotBlocked(chrome, page);
    expectBlocked(chrome, "https://reddit.com/embed", "sub_frame", [page]);
    expectBlocked(chrome, "https://youtube.com/shorts/1", "sub_frame", [page]);
    expectBlocked(chrome, "https://reddit.com/embed", "sub_frame", [
      page,
      "https://youtube.com/feed/embed",
    ]);
  });

  it("changing_the_exceptions_applies_without_a_moment_unblocked", async () => {
    await blocking(["reddit.com"]);
    expectBlocked(chrome, "https://old.reddit.com/");
    const before = chrome.dnr.history.length;

    chrome.host.changeBlocklist(
      blocklist("work", ["reddit.com"], { exceptions: ["old.reddit.com"] }),
    );
    await settle();

    expectNotBlocked(chrome, "https://old.reddit.com/r/rust");
    expectBlocked(chrome, "https://www.reddit.com/");

    chrome.host.changeBlocklist(blocklist("work", ["reddit.com"]));
    await settle();

    expectBlocked(chrome, "https://old.reddit.com/r/rust");
    const committed = chrome.dnr.history.slice(before);
    expect(committed.length).toBeGreaterThan(1);
    for (const rules of committed) {
      // What no version of the list exempts was blocked all along.
      expect(
        chrome.dnr.verdictUnder(rules, "https://www.reddit.com/").kind,
        JSON.stringify(rules),
      ).toBe("redirect");
    }
  });

  const OTHER = blocklist("work", ["youtube.com"]);
  it.each([
    ["no exceptions field", { ...OTHER, exceptions: undefined }],
    ["exceptions that are not a list", { ...OTHER, exceptions: "reddit.com" }],
    [
      "more than 200 exceptions",
      {
        ...OTHER,
        exceptions: Array.from(
          { length: 201 },
          (_, at) => `free-${at}.example`,
        ),
      },
    ],
  ])(
    "a_list_whose_exceptions_do_not_validate_is_refused_whole (%s)",
    async (_label, list) => {
      await blocking(["reddit.com"]);
      chrome.host.replyToBlocklist("work", {
        type: "blocklist",
        blocklist: list,
      });

      chrome.host.notifyBlocklistChanged("work");
      await settle();

      expect(chrome.host.port.requests("get_blocklist")).toHaveLength(2);
      expectBlocked(chrome, "https://reddit.com/");
      expectNotBlocked(chrome, "https://youtube.com/");
    },
  );

  it("an_exception_that_is_not_text_or_too_long_exempts_nothing", async () => {
    // keitora-core's MAX_PATTERN_LEN is 512 bytes; this one is 513.
    const tooLong = patternOfLength("old.reddit.com", 513);
    await blocking(["reddit.com", "youtube.com"], {
      exceptions: [
        42,
        null,
        { pattern: "old.reddit.com" },
        tooLong,
        "music.youtube.com",
      ] as unknown as string[],
    });

    expectBlocked(chrome, "https://old.reddit.com/");
    expectBlocked(chrome, `https://${tooLong}`);
    expectBlocked(chrome, "https://reddit.com/");
    expectNotBlocked(chrome, "https://music.youtube.com/");
    expectBlocked(chrome, "https://www.youtube.com/");
  });
});

describe("a large list", () => {
  it("applies_500_targets_and_200_exceptions_mostly_with_paths", async () => {
    // keitora-core's MAX_TARGETS (500) and MAX_EXCEPTIONS (200), with nine
    // targets in ten carrying a path: 90 sites with 5 paths each, one target
    // near the longest pattern, 25 IPv4 and 24 IPv6 addresses.
    const longTarget = patternOfLength("long.example", 400);
    const targets: string[] = [longTarget];
    for (let host = 0; host < 90; host += 1) {
      for (let path = 0; path < 5; path += 1) {
        targets.push(
          path === 4
            ? `site-${host}.example/topic-4/deep/er`
            : `site-${host}.example/topic-${path}`,
        );
      }
    }
    for (let at = 0; at < 25; at += 1) {
      targets.push(`10.0.${at}.1`);
    }
    for (let at = 0; at < 24; at += 1) {
      targets.push(`[2001:db8::${(at + 1).toString(16)}]`);
    }
    // 150 exceptions with a path below a target, 49 subdomains, and one
    // pattern of the longest length below the long target.
    const exceptions: string[] = [];
    for (let at = 0; at < 150; at += 1) {
      exceptions.push(
        `site-${at % 90}.example/topic-${Math.floor(at / 90)}/free-${at}`,
      );
    }
    for (let at = 0; at < 49; at += 1) {
      exceptions.push(`free.site-${at}.example`);
    }
    exceptions.push(`${longTarget}/${"x".repeat(512 - longTarget.length - 1)}`);
    expect(targets).toHaveLength(500);
    expect(exceptions).toHaveLength(200);

    await blocking(targets, { exceptions });

    expect(chrome.dnr.refused).toEqual([]);
    expect(chrome.dnr.history.length).toBeGreaterThan(0);
    // Path targets, first to last.
    expectBlocked(chrome, "https://site-0.example/topic-0");
    expectBlocked(chrome, "https://www.site-45.example/topic-2/watch?v=1");
    expectBlocked(chrome, "https://site-89.example/topic-4/deep/er/more");
    expectNotBlocked(chrome, "https://site-0.example/");
    expectNotBlocked(chrome, "https://site-0.example/topic-0x");
    expectNotBlocked(chrome, "https://site-89.example/topic-5");
    expectNotBlocked(chrome, "https://site-89.example/topic-4/deep");
    expectNotBlocked(chrome, "https://site-90.example/topic-0");
    // A target near the longest pattern still blocks below its path.
    expectBlocked(chrome, `https://${longTarget}/page`);
    // Exceptions with a path, and subdomain exceptions.
    expectNotBlocked(chrome, "https://site-0.example/topic-0/free-0/page");
    expectNotBlocked(chrome, "https://site-59.example/topic-1/free-149");
    expectBlocked(chrome, "https://site-59.example/topic-1/free-150");
    expectNotBlocked(chrome, "https://free.site-10.example/topic-0");
    expectBlocked(chrome, "https://www.site-10.example/topic-0");
    // Addresses.
    expectBlocked(chrome, "http://10.0.0.1/");
    expectBlocked(chrome, "http://10.0.24.1:8080/x");
    expectNotBlocked(chrome, "http://10.0.25.1/");
    expectBlocked(chrome, "http://[2001:db8::1]/");
    expectBlocked(chrome, "http://[2001:db8::18]/");
    expectNotBlocked(chrome, "http://[2001:db8::19]/");
  });
});

describe("a browser that cannot check regexes", () => {
  it.each([
    ["missing", undefined],
    [
      "throwing",
      () => {
        throw new Error("isRegexSupported is not available");
      },
    ],
  ])(
    "still_blocks_when_regexes_cannot_be_checked (%s)",
    async (_label, replacement) => {
      Reflect.set(
        chrome.api.declarativeNetRequest,
        "isRegexSupported",
        replacement,
      );

      await blocking(["reddit.com", "youtube.com/shorts"], {
        exceptions: ["old.reddit.com"],
      });

      expect(chrome.dnr.refused).toEqual([]);
      expectBlocked(chrome, "https://reddit.com/");
      expectNotBlocked(chrome, "https://old.reddit.com/");
      // A path the browser was not asked about counts as refused: its
      // target blocks the whole host instead, never nothing.
      expectBlocked(chrome, "https://youtube.com/shorts/1");
      await chrome.navigate("https://youtube.com/shorts/1");
      expectTabBlocked(chrome, "https://youtube.com/shorts/1");
    },
  );
});
