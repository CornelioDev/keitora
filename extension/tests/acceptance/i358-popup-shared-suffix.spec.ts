// SPDX-License-Identifier: MIT OR Apache-2.0
// @vitest-environment jsdom

// Issue #358, standard depth: the popup must not drop a `www.` that leaves a
// suffix others register under, since blocking it blocks all of their sites.
//  - Stays before a generic category under a country code, or a listed domain:
//      keeps_www_in_front_of_a_shared_suffix
//  - Goes before anything else, as before: drops_www_in_front_of_anything_else
//  - The same for the blocked site, on the extension's block page:
//      keeps_www_for_the_blocked_site_on_the_block_page
//  - The host shown is the one added: adds_the_very_host_it_shows

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import * as page from "./support/t4-4-block-page";
import { SESSION, openPopup, visible } from "./support/t6-16-popup";

const LISTS = "keitora:blocklists";
const CHECK = "keitora:check-site";
const ADD = "keitora:add-site";

let chrome: page.ChromeFake;

beforeEach(() => {
  vi.useFakeTimers({ now: page.NOW });
  chrome = new page.ChromeFake();
  const lists = [{ id: "work", name: "111" }];
  chrome.answers.set(SESSION, () => ({ type: SESSION, status: "idle" }));
  chrome.answers.set(LISTS, () => ({ type: LISTS, lists }));
  chrome.answers.set(CHECK, () => ({ type: CHECK, result: "can_add" }));
  chrome.answers.set(ADD, () => ({ type: ADD, result: "added" }));
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function open(url: string): Promise<void> {
  chrome.activeTab = { id: 1, url };
  await openPopup(chrome);
  await page.flush();
}

/** Every host name a person reads in the popup. */
function hostsShown(): string[] {
  const text = page.withoutSentinels(visible());
  return text.match(/[a-z0-9-]+(\.[a-z0-9-]+)+/g) ?? [];
}

/** Expects the popup to show `site`, and no other host, and to ask about it. */
function expectOffered(site: string): void {
  expect(hostsShown()).toEqual([site]);
  const asked = { type: CHECK, blocklistId: "work", site };
  expect(chrome.sent).toContainEqual(asked);
}

const SHARED =
  "gov.uk gob.mx gob.do com.au co.jp org.uk ac.uk github.io nhs.uk admin.ch";

describe("the site the popup offers", () => {
  it.each(SHARED.split(" "))(
    "keeps_www_in_front_of_a_shared_suffix: %s",
    async (suffix) => {
      await open(`https://www.${suffix}/browse`);

      expectOffered(`www.${suffix}`);
    },
  );

  it.each([
    "youtube.com",
    "gov.com", // A generic category, but not under a country code.
    "bbc.uk", // Under a country code, but not a generic category.
    "bbc.co.uk", // Someone's own site under a shared suffix, as the next two.
    "service.gov.uk",
    "someone.github.io",
    "notgithub.io", // Only ends like a listed domain.
  ])("drops_www_in_front_of_anything_else: %s", async (site) => {
    await open(`https://www.${site}/`);

    expectOffered(site);
  });

  it("keeps_www_for_the_blocked_site_on_the_block_page", async () => {
    const blocked = encodeURIComponent("http://WWW.GOV.UK.:8080/browse");
    const path = `block-page/index.html?url=${blocked}`;

    await open(chrome.api.runtime.getURL(path));

    expectOffered("www.gov.uk");
  });

  it("adds_the_very_host_it_shows", async () => {
    await open("https://www.gov.uk/");
    const shown = hostsShown();

    document.querySelector("button")?.click();
    await page.flush();

    expect(shown).toEqual(["www.gov.uk"]);
    const added = { type: ADD, blocklistId: "work", site: "www.gov.uk" };
    expect(chrome.sent).toContainEqual(added);
    expect(chrome.sent).not.toContainEqual({ ...added, site: "gov.uk" });
  });
});
