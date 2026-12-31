// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for the rule the maintainer approved on 2026-12-31: a
// target `www.x`, where `x` has a dot, also covers `x` itself, and no other
// subdomain of it, so that leaving out the `www.` is no way around a block.
// Test depth: critical (it decides what is blocked, docs/workflow.md).
//
// The meaning of the rule, case by case, is in the shared fixture
// (crates/keitora-core/tests/acceptance/site_matcher.json, cases `*www*` and
// `bare_domain_exception_*`). t4-3-fixture.spec.ts runs each of them through
// the `declarativeNetRequest` rules, for pages and frames, and through the
// navigation listener. This file covers what one small list cannot show, in
// both ways: large lists within Chrome's limits (1,000 regex rules, the size
// of one regex), and a browser that cannot check regexes.
//
//  - A list of 500 `www.` targets, keitora-core's most, still applies, and
//    stays exact
//      applies_500_www_targets_and_blocks_no_sibling
//      applies_500_www_targets_with_a_path_and_blocks_only_that_path
//      applies_100_www_targets_with_a_path_of_their_own
//  - If it cannot stay exact, it blocks more, never less, and the rules are
//    never refused
//      still_blocks_500_www_targets_with_a_path_of_their_own
//      still_blocks_the_bare_domain_when_regexes_cannot_be_checked

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  expectBlocked,
  expectNotBlocked,
  expectTabBlocked,
  expectTabNotBlocked,
  launchBlocking,
} from "./support/t4-2-worker";

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** `count` targets, made by `pattern` from 0 up. */
function targets(count: number, pattern: (at: number) => string): string[] {
  return Array.from({ length: count }, (_, at) => pattern(at));
}

/** Starts the worker in a focus on `patterns`, whose rules Chrome accepts. */
async function blocking(patterns: string[]): Promise<void> {
  await launchBlocking(chrome, blocklist("work", patterns));
  expect(chrome.dnr.refused).toEqual([]);
  expect(chrome.dnr.history.length).toBeGreaterThan(0);
}

/** The tab of the next navigation: each address gets a tab of its own. */
let nextTab = 100;

/** Checks that the rules and the navigation listener both block `url`. */
async function expectBlockedBothWays(url: string): Promise<void> {
  expectBlocked(chrome, url);
  expectBlocked(chrome, url, "sub_frame");
  const tabId = nextTab++;
  await chrome.navigate(url, "commit", { tabId });
  expectTabBlocked(chrome, url, tabId);
}

/** Checks that neither the rules nor the navigation listener block `url`. */
async function expectNotBlockedEitherWay(url: string): Promise<void> {
  expectNotBlocked(chrome, url);
  expectNotBlocked(chrome, url, "sub_frame");
  const tabId = nextTab++;
  await chrome.navigate(url, "commit", { tabId });
  expectTabNotBlocked(chrome, url, tabId);
}

describe("a large list of www. targets", () => {
  it("applies_500_www_targets_and_blocks_no_sibling", async () => {
    // Bare domains of two and three labels, in turn.
    const bare = (at: number) =>
      at % 2 === 0 ? `site-${at}.example` : `site-${at}.co.example`;
    await blocking(targets(500, (at) => `www.${bare(at)}`));

    for (const at of [0, 1, 250, 251, 498, 499]) {
      await expectBlockedBothWays(`https://${bare(at)}/page`);
      await expectBlockedBothWays(`https://www.${bare(at)}/page`);
      await expectNotBlockedEitherWay(`https://old.${bare(at)}/page`);
      await expectNotBlockedEitherWay(`https://a.b.${bare(at)}/page`);
    }
    await expectNotBlockedEitherWay("https://site-500.example/");
    await expectNotBlockedEitherWay("https://co.example/");
  });

  it("applies_500_www_targets_with_a_path_and_blocks_only_that_path", async () => {
    await blocking(targets(500, (at) => `www.site-${at}.example/shorts`));

    for (const at of [0, 250, 499]) {
      const bare = `site-${at}.example`;
      await expectBlockedBothWays(`https://${bare}/shorts/abc`);
      await expectBlockedBothWays(`https://www.${bare}/shorts/abc`);
      await expectNotBlockedEitherWay(`https://${bare}/watch`);
      await expectNotBlockedEitherWay(`https://www.${bare}/watch`);
      await expectNotBlockedEitherWay(`https://old.${bare}/shorts/abc`);
    }
  });

  it("applies_100_www_targets_with_a_path_of_their_own", async () => {
    await blocking(
      targets(100, (at) => `www.site-${at}.example/topic-${at}/news`),
    );

    for (const at of [0, 50, 99]) {
      const bare = `site-${at}.example`;
      await expectBlockedBothWays(`https://${bare}/topic-${at}/news/1`);
      await expectBlockedBothWays(`https://www.${bare}/topic-${at}/news/1`);
      await expectNotBlockedEitherWay(`https://${bare}/topic-${at}`);
      // Another site's path.
      await expectNotBlockedEitherWay(`https://${bare}/topic-7/news/1`);
      await expectNotBlockedEitherWay(`https://old.${bare}/topic-${at}/news`);
    }
  });

  it("still_blocks_500_www_targets_with_a_path_of_their_own", async () => {
    // Too many paths for one regex rule each on both hosts: a site may be
    // blocked whole by the rules, but its other subdomains never are.
    await blocking(targets(500, (at) => `www.site-${at}.example/topic-${at}`));

    for (const at of [0, 250, 499]) {
      const bare = `site-${at}.example`;
      await expectBlockedBothWays(`https://${bare}/topic-${at}/1`);
      await expectBlockedBothWays(`https://www.${bare}/topic-${at}/1`);
      await expectNotBlockedEitherWay(`https://old.${bare}/topic-${at}/1`);
    }
  });
});

describe("a browser that cannot check regexes", () => {
  it("still_blocks_the_bare_domain_when_regexes_cannot_be_checked", async () => {
    Reflect.set(chrome.api.declarativeNetRequest, "isRegexSupported", () => {
      throw new Error("isRegexSupported is not available");
    });
    await blocking(["www.reddit.com", "www.youtube.com/shorts"]);

    await expectBlockedBothWays("https://reddit.com/");
    await expectBlockedBothWays("https://www.reddit.com/");
    await expectBlockedBothWays("https://youtube.com/shorts/abc");
    await expectBlockedBothWays("https://www.youtube.com/shorts/abc");
  });
});
