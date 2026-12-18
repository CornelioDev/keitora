// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.2: the dynamic `declarativeNetRequest` rules the
// worker applies for the active blocklist, judged by what the browser would do
// with a request (support/t4-2-dnr.ts) rather than by the rules' shape. The
// meaning of a pattern is keitora-core's (crates/keitora-core/src/site.rs).
// The criteria are listed in t4-2-connection.spec.ts.
//
//  - AC-5 one redirect per host-only site target, for main_frame and
//    sub_frame, to the block page naming the request's host
//      redirects_a_listed_site_to_the_block_page_naming_its_host
//      redirects_frames_as_well_as_pages_and_nothing_else
//      covers_subdomains_by_whole_labels_only
//      a_wildcard_pattern_means_the_same_as_its_domain
//      ignores_letter_case_full_width_letters_and_a_trailing_dot_in_patterns
//      matches_unicode_hosts_by_their_punycode
//      an_ip_address_covers_only_itself
//      a_pattern_ending_in_a_slash_covers_the_whole_host
//      ignores_application_targets
//      a_path_target_does_not_block_the_rest_of_its_host
//      exceptions_do_not_unblock_a_host_target_yet
//      applies_a_list_of_500_sites
//      replaces_the_previous_list_without_a_moment_unblocked
//      leaves_no_rule_of_a_previous_run_once_a_list_is_applied

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  appTarget,
  blocklist,
  expectBlocked,
  expectNotBlocked,
  launchBlocking,
  persistedRule,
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

describe("what a site target redirects", () => {
  it("redirects_a_listed_site_to_the_block_page_naming_its_host", async () => {
    await blocking(["reddit.com"]);

    expectBlocked(chrome, "https://reddit.com/");
    expectBlocked(chrome, "https://reddit.com/r/rust/comments/1?sort=new");
    expectBlocked(chrome, "http://reddit.com/");
    expectBlocked(chrome, "https://REDDIT.com/");
    expectNotBlocked(chrome, "https://example.com/");
  });

  it("redirects_frames_as_well_as_pages_and_nothing_else", async () => {
    await blocking(["reddit.com"]);

    expectBlocked(chrome, "https://reddit.com/embed", "main_frame");
    expectBlocked(chrome, "https://reddit.com/embed", "sub_frame");
    expectNotBlocked(chrome, "https://reddit.com/logo.png", "image");
    expectNotBlocked(chrome, "https://reddit.com/api", "xmlhttprequest");
  });

  it("covers_subdomains_by_whole_labels_only", async () => {
    await blocking(["reddit.com"]);

    expectBlocked(chrome, "https://old.reddit.com/");
    expectBlocked(chrome, "https://a.b.reddit.com/x");
    expectNotBlocked(chrome, "https://notreddit.com/");
    expectNotBlocked(chrome, "https://reddit.com.evil.example/");
    expectNotBlocked(chrome, "https://reddit.co/");
    expectNotBlocked(chrome, "https://evil.example/?next=reddit.com");
    expectNotBlocked(chrome, "https://evil.example/reddit.com/");
    expectNotBlocked(chrome, "https://evil.example/#reddit.com");
  });

  it("a_wildcard_pattern_means_the_same_as_its_domain", async () => {
    await blocking(["*.reddit.com"]);

    expectBlocked(chrome, "https://reddit.com/");
    expectBlocked(chrome, "https://old.reddit.com/");
    expectNotBlocked(chrome, "https://notreddit.com/");
  });

  it("ignores_letter_case_full_width_letters_and_a_trailing_dot_in_patterns", async () => {
    await blocking(["REDDIT.Com", "ｅｘａｍｐｌｅ.net", "news.example."]);

    expectBlocked(chrome, "https://reddit.com/");
    expectBlocked(chrome, "https://example.net/");
    expectBlocked(chrome, "https://news.example/");
    expectBlocked(chrome, "https://www.news.example/");
  });

  it("matches_unicode_hosts_by_their_punycode", async () => {
    await blocking(["bücher.example", "xn--caf-dma.example"]);

    expectBlocked(chrome, "https://bücher.example/");
    expectBlocked(chrome, "https://xn--bcher-kva.example/");
    expectBlocked(chrome, "https://shop.bücher.example/");
    expectBlocked(chrome, "https://café.example/");
    expectNotBlocked(chrome, "https://bucher.example/");
    expectNotBlocked(chrome, "https://cafe.example/");
  });

  it("an_ip_address_covers_only_itself", async () => {
    // `2130706434` is how WHATWG may also write 127.0.0.2.
    await blocking(["127.0.0.1", "2130706434"]);

    expectBlocked(chrome, "http://127.0.0.1/");
    expectBlocked(chrome, "http://127.0.0.1:3000/app");
    expectBlocked(chrome, "http://127.0.0.2/");
    expectNotBlocked(chrome, "http://127.0.0.10/");
    expectNotBlocked(chrome, "http://27.0.0.1/");
    expectNotBlocked(chrome, "http://127.0.0.3/");
  });

  it("a_pattern_ending_in_a_slash_covers_the_whole_host", async () => {
    // site.rs: a trailing `/` in a pattern is ignored, so this one has no path.
    await blocking(["example.org/"]);

    expectBlocked(chrome, "https://example.org/");
    expectBlocked(chrome, "https://example.org/any/page");
    expectBlocked(chrome, "https://www.example.org/");
  });

  it("ignores_application_targets", async () => {
    await blocking([], {
      targets: [
        appTarget("Reddit", "reddit.exe"),
        appTarget("reddit.com", "reddit.com"),
        { kind: "site", pattern: "youtube.com" },
      ],
    });

    expectNotBlocked(chrome, "https://reddit.com/");
    expectBlocked(chrome, "https://youtube.com/");
  });
});

describe("what T-4.2 leaves to T-4.3", () => {
  it("a_path_target_does_not_block_the_rest_of_its_host", async () => {
    await blocking(["youtube.com/shorts", "reddit.com"]);

    expectNotBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://youtube.com/watch?v=1");
    expectNotBlocked(chrome, "https://www.youtube.com/feed");
    expectBlocked(chrome, "https://reddit.com/");
  });

  it("exceptions_do_not_unblock_a_host_target_yet", async () => {
    // Until T-4.3 applies exceptions, the worker fails closed.
    await blocking(["reddit.com"], {
      exceptions: ["reddit.com/r/rust", "old.reddit.com"],
    });

    expectBlocked(chrome, "https://reddit.com/r/rust");
    expectBlocked(chrome, "https://old.reddit.com/");
  });
});

describe("the rule set", () => {
  it("applies_a_list_of_500_sites", async () => {
    // keitora-core's MAX_TARGETS.
    const sites = Array.from({ length: 500 }, (_, at) => `site-${at}.example`);

    await blocking(sites);

    expectBlocked(chrome, "https://site-0.example/");
    expectBlocked(chrome, "https://site-250.example/");
    expectBlocked(chrome, "https://www.site-499.example/");
    expectNotBlocked(chrome, "https://site-500.example/");
    expect(chrome.dnr.refused).toEqual([]);
  });

  it("replaces_the_previous_list_without_a_moment_unblocked", async () => {
    await blocking(["reddit.com"]);
    const before = chrome.dnr.history.length;

    chrome.host.changeBlocklist(blocklist("work", ["youtube.com"]));
    await settle();

    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
    const committed = chrome.dnr.history.slice(before);
    expect(committed.length).toBeGreaterThan(0);
    for (const rules of committed) {
      const blocksOne = ["https://reddit.com/", "https://youtube.com/"].some(
        (url) => chrome.dnr.verdictUnder(rules, url).kind === "redirect",
      );
      expect(blocksOne, JSON.stringify(rules)).toBe(true);
    }
  });

  it("leaves_no_rule_of_a_previous_run_once_a_list_is_applied", async () => {
    chrome.dnr.preload([
      persistedRule(1, "persisted.example"),
      persistedRule(7, "older.example"),
    ]);

    await blocking(["reddit.com"]);

    expectBlocked(chrome, "https://reddit.com/");
    expectNotBlocked(chrome, "https://persisted.example/");
    expectNotBlocked(chrome, "https://older.example/");
  });
});
