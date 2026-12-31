// SPDX-License-Identifier: MIT OR Apache-2.0
// @vitest-environment jsdom

// Acceptance tests for T-6.17, "Add the current site to a blocklist from the
// extension's popup" (docs/roadmap.md), the popup. Test depth: critical. What
// the worker answers is in t6-17-worker.spec.ts, with the contract. The fake
// `chrome.i18n` answers every key with `[[key]]` or `[[key:a|b]]`, so no test
// depends on the names of the messages or on their wording.
//
//  - AC-1 the user chooses the blocklist and adds the site of the tab
//      offers_the_site_of_the_tab_and_every_blocklist
//      names_the_site_without_its_port_its_trailing_dots_and_www
//      names_the_blocked_site_on_the_block_page
//      adds_the_site_to_the_chosen_blocklist_and_says_so
//      appears_when_keitora_can_be_reached_again
//  - AC-2 it says when the site is already there, or why it can't be added
//      says_why_the_site_cannot_be_added_and_disables_the_button
//      says_why_the_service_did_not_add_it
//      says_that_it_failed_when_the_answer_does_not_come_or_is_malformed
//      says_that_a_page_without_a_site_cannot_be_added
//      says_to_create_a_blocklist_when_there_is_none
//      offers_nothing_when_the_blocklists_cannot_be_read
//      never_shows_an_answer_for_another_blocklist
//  - AC-3 it can only add a site
//      sends_one_request_for_two_quick_presses
//      has_no_control_but_the_choice_and_the_button
//      sends_only_the_host_never_the_address
//      shows_the_name_of_a_blocklist_as_text_never_as_markup
//  - Hard rules: every text is localized, and controls have a label
//      takes_its_text_from_the_locales

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeFake,
  MarkupGuard,
  NOW,
  controls,
  flush,
  withoutSentinels,
} from "./support/t4-4-block-page";
import { SESSION, openPopup, visible } from "./support/t6-16-popup";

const LISTS = "keitora:blocklists";
const CHECK = "keitora:check-site";
const ADD = "keitora:add-site";

const WORK = { id: "work", name: "111" };
const PLAY = { id: "play", name: "222" };

/** Every reason the popup gives for not adding a site. */
const REASONS = ["already", "excepted", "full", "strict", "failed"];

interface Question {
  type: string;
  blocklistId: string;
  site: string;
}

let chrome: ChromeFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeFake();
  chrome.answers.set(SESSION, () => ({ type: SESSION, status: "idle" }));
  answerLists([WORK, PLAY]);
  answerCheck("can_add");
  answerAdd("added");
  visit("https://news.example/");
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function answerLists(lists: unknown): void {
  chrome.answers.set(LISTS, () => ({ type: LISTS, lists }));
}

function answerCheck(result: unknown): void {
  chrome.answers.set(CHECK, () => ({ type: CHECK, result }));
}

function answerAdd(result: unknown): void {
  chrome.answers.set(ADD, () => ({ type: ADD, result }));
}

/** Holds the answers to the messages of a type until the test gives them. */
function holdAnswers(type: string): (id: string, result: string) => void {
  const waiting = new Map<string, (answer: unknown) => void>();
  chrome.answers.set(
    type,
    (message) =>
      new Promise((resolve) => {
        waiting.set((message as Question).blocklistId, resolve);
      }),
  );
  return (id, result) => {
    const resolve = waiting.get(id);
    expect(resolve, `no ${type} for ${id}`).toBeDefined();
    resolve?.({ type, result });
  };
}

function visit(url: string | undefined): void {
  chrome.activeTab = url === undefined ? { id: 1 } : { id: 1, url };
}

async function open(): Promise<void> {
  await openPopup(chrome);
  await flush();
}

/** The one shown control of a kind, or `null`. */
function shown<K extends "select" | "button">(
  tag: K,
): HTMLElementTagNameMap[K] | null {
  const found = [...document.querySelectorAll(tag)].filter(
    (one) => one.closest("[hidden]") === null,
  );
  expect(found.length, tag).toBeLessThanOrEqual(1);
  return found[0] ?? null;
}

function chooser(): HTMLSelectElement {
  const select = shown("select");
  if (select === null) {
    throw new Error("the popup shows no blocklists to choose from");
  }
  return select;
}

function button(): HTMLButtonElement {
  const found = shown("button");
  if (found === null) {
    throw new Error("the popup shows no button");
  }
  return found;
}

async function choose(id: string): Promise<void> {
  const select = chooser();
  select.value = id;
  expect(select.value).toBe(id);
  select.dispatchEvent(new Event("change", { bubbles: true }));
  await flush();
}

async function press(): Promise<void> {
  button().click();
  await flush();
}

function sent(type: string): unknown[] {
  return chrome.sent.filter((one) => (one as Question).type === type);
}

/** What a screen reader is told as it changes: the shown live regions. */
function said(): string {
  return [
    ...document.querySelectorAll(
      '[role="status"], [role="alert"], [aria-live="polite"], [aria-live="assertive"], output',
    ),
  ]
    .filter((region) => region.closest("[hidden]") === null)
    .map((region) => {
      const copy = region.cloneNode(true) as HTMLElement;
      for (const element of copy.querySelectorAll("[hidden]")) {
        element.remove();
      }
      return copy.textContent ?? "";
    })
    .join(" ")
    .replace(/\s+/g, " ")
    .trim();
}

/** What is said when the check gives `result`. */
async function saidFor(result: string): Promise<string> {
  answerCheck(result);
  await open();
  return said();
}

describe("the site of the tab", () => {
  it("offers_the_site_of_the_tab_and_every_blocklist", async () => {
    await open();

    expect(visible()).toContain("news.example");
    const select = chooser();
    expect([...select.options].map((one) => [one.value, one.text])).toEqual([
      ["work", "111"],
      ["play", "222"],
    ]);
    const name =
      select.labels[0]?.textContent ?? select.getAttribute("aria-label");
    expect(name).toMatch(/\[\[.+\]\]/);
    expect(button().textContent).toMatch(/\[\[.+\]\]/);
    expect(button().disabled).toBe(false);
    expect(sent(CHECK)).toEqual([
      { type: CHECK, blocklistId: select.value, site: "news.example" },
    ]);
    expect(sent(ADD)).toEqual([]);
  });

  it.each([
    ["https://www.news.example:8443/live", "news.example"],
    ["http://NEWS.example../", "news.example"],
    ["https://live.news.example/", "live.news.example"],
    ["https://www.www.news.example/", "www.news.example"],
    // Nothing is left of these without the `www.`, or only a whole domain.
    ["https://www.example/", "www.example"],
    ["https://www/", "www"],
    ["http://localhost:3000/", "localhost"],
    ["https://münchen.example/", "xn--mnchen-3ya.example"],
    ["http://127.0.0.1:8080/", "127.0.0.1"],
    ["http://[::1]:8080/", "[::1]"],
  ])(
    "names_the_site_without_its_port_its_trailing_dots_and_www: %s",
    async (url, site) => {
      visit(url);
      await open();

      expect(sent(CHECK)).toEqual([{ type: CHECK, blocklistId: "work", site }]);
      await press();
      expect(sent(ADD)).toEqual([{ type: ADD, blocklistId: "work", site }]);
    },
  );

  it("names_the_blocked_site_on_the_block_page", async () => {
    const blocked = encodeURIComponent("https://www.news.example/live?zq=1");
    visit(chrome.api.runtime.getURL(`block-page/index.html?url=${blocked}`));
    answerCheck("already");
    await open();

    expect(visible()).toContain("news.example");
    expect(sent(CHECK)).toEqual([
      { type: CHECK, blocklistId: "work", site: "news.example" },
    ]);
  });

  it("adds_the_site_to_the_chosen_blocklist_and_says_so", async () => {
    await open();
    await choose("play");
    expect(sent(CHECK).at(-1)).toEqual({
      type: CHECK,
      blocklistId: "play",
      site: "news.example",
    });
    const before = said();

    await press();

    expect(sent(ADD)).toEqual([
      { type: ADD, blocklistId: "play", site: "news.example" },
    ]);
    const after = said();
    expect(after).not.toBe(before);
    expect(button().disabled).toBe(true);
    // It stays said while the popup asks for the session.
    await flush(5_000);
    expect(said()).toBe(after);
    expect(after).not.toBe(await saidFor("already"));
  });

  it("appears_when_keitora_can_be_reached_again", async () => {
    chrome.answers.set(SESSION, () => ({
      type: SESSION,
      status: "unreachable",
    }));
    await open();
    expect(shown("select")).toBeNull();
    expect(shown("button")).toBeNull();

    chrome.answers.set(SESSION, () => ({ type: SESSION, status: "idle" }));
    await flush(2_000);
    await flush();

    expect(button().disabled).toBe(false);
    await press();
    expect(sent(ADD)).toHaveLength(1);
  });
});

describe("why a site cannot be added", () => {
  it("says_why_the_site_cannot_be_added_and_disables_the_button", async () => {
    const texts = new Set([await saidFor("can_add")]);
    expect(button().disabled).toBe(false);

    for (const reason of REASONS) {
      const text = await saidFor(reason);
      expect(texts, `${reason} is said as another is`).not.toContain(text);
      texts.add(text);
      expect(button().disabled, reason).toBe(true);
    }
    // No text of their own is asked of these, but they aren't kept quiet.
    const canAdd = await saidFor("can_add");
    for (const reason of ["not_found", "invalid"]) {
      expect(await saidFor(reason), reason).not.toBe(canAdd);
      expect(button().disabled, reason).toBe(true);
    }

    // And it is offered again for a blocklist that can take it.
    chrome.answers.set(CHECK, (message) => ({
      type: CHECK,
      result: (message as Question).blocklistId === "work" ? "full" : "can_add",
    }));
    await open();
    expect(button().disabled).toBe(true);
    await choose("play");
    expect(button().disabled).toBe(false);
    expect(said()).toBe(canAdd);
  });

  it("says_why_the_service_did_not_add_it", async () => {
    for (const reason of REASONS) {
      const expected = await saidFor(reason);
      answerCheck("can_add");
      answerAdd(reason);
      await open();

      await press();

      expect(said(), reason).toBe(expected);
      expect(button().disabled, reason).toBe(true);
    }
  });

  it.each<[string, () => unknown]>([
    ["a rejected send", () => Promise.reject(new Error("no receiving end"))],
    ["nothing", () => undefined],
    ["an unknown result", () => ({ type: "zq", result: "zq" })],
    ["no result", () => ({ type: CHECK })],
  ])(
    "says_that_it_failed_when_the_answer_does_not_come_or_is_malformed: %s",
    async (_, reply) => {
      const failed = await saidFor("failed");

      chrome.answers.set(CHECK, reply);
      await open();
      expect(said()).toBe(failed);
      expect(button().disabled).toBe(true);

      answerCheck("can_add");
      chrome.answers.set(ADD, reply);
      await open();
      await press();
      expect(said()).toBe(failed);
    },
  );

  it.each([
    ["a page whose address the extension may not read", undefined],
    ["a page of the browser", "chrome://extensions/"],
    ["a file", "file:///C:/zq/index.html"],
    ["an empty tab", "about:blank"],
    ["the popup itself", "own:popup/index.html"],
    ["the block page of no site", "own:block-page/index.html"],
    [
      "the block page of something else",
      "own:block-page/index.html?url=file%3A%2F%2F%2FC%3A%2Fzq",
    ],
    [
      "a page of another extension",
      "chrome-extension://otherextensionxxxxxxxxxxxxxxxxxx/block-page/index.html?url=https%3A%2F%2Fnews.example%2F",
    ],
  ])(
    "says_that_a_page_without_a_site_cannot_be_added: %s",
    async (_, address) => {
      await open();
      const offered = visible();

      const own = address?.startsWith("own:");
      visit(
        own === true
          ? chrome.api.runtime.getURL(address?.slice("own:".length) ?? "")
          : address,
      );
      await open();

      expect(visible()).not.toBe(offered);
      expect(visible()).not.toContain("news.example");
      expect(shown("select")).toBeNull();
      expect(shown("button")).toBeNull();
      expect([...sent(CHECK), ...sent(ADD)]).toEqual([]);

      // The same is said when the tab can't be read at all.
      const text = visible();
      chrome.tabQueryFails = true;
      await open();
      expect(visible()).toBe(text);
    },
  );

  it("says_to_create_a_blocklist_when_there_is_none", async () => {
    visit(undefined);
    await open();
    const noSite = visible();

    visit("https://news.example/");
    answerLists([]);
    await open();

    expect(visible()).toMatch(/\[\[.+\]\]/);
    expect(visible()).not.toBe(noSite);
    expect(shown("button")?.disabled ?? true).toBe(true);
    expect(sent(CHECK)).toEqual([]);
  });

  it.each<[string, unknown]>([
    ["not read", null],
    ["malformed", "zq"],
    ["malformed inside", [{ id: 7, name: "111" }]],
  ])(
    "offers_nothing_when_the_blocklists_cannot_be_read: %s",
    async (_, lists) => {
      answerLists([]);
      await open();
      const none = visible();

      answerLists(lists);
      await open();

      // It must not say that there are none.
      expect(visible()).not.toBe(none);
      expect(shown("button")?.disabled ?? true).toBe(true);
      expect(sent(CHECK)).toEqual([]);
    },
  );
});

describe("an answer that comes late", () => {
  it("never_shows_an_answer_for_another_blocklist: a check", async () => {
    const canAdd = await saidFor("can_add");
    const answerFor = holdAnswers(CHECK);
    await open();
    expect(button().disabled).toBe(true);

    await choose("play");
    answerFor("work", "can_add");
    await flush();
    expect(button().disabled, "play isn't checked yet").toBe(true);

    answerFor("play", "can_add");
    await flush();
    expect(said()).toBe(canAdd);
    expect(button().disabled).toBe(false);
  });

  it("never_shows_an_answer_for_another_blocklist: an earlier check", async () => {
    const canAdd = await saidFor("can_add");
    const answerFor = holdAnswers(CHECK);
    await open();
    await choose("play");

    answerFor("play", "can_add");
    await flush();
    answerFor("work", "full");
    await flush();

    expect(said()).toBe(canAdd);
    expect(button().disabled).toBe(false);
  });

  it("never_shows_an_answer_for_another_blocklist: an addition", async () => {
    const full = await saidFor("full");
    chrome.answers.set(CHECK, (message) => ({
      type: CHECK,
      result: (message as Question).blocklistId === "work" ? "can_add" : "full",
    }));
    const answerFor = holdAnswers(ADD);
    await open();
    await press();

    await choose("play");
    answerFor("work", "added");
    await flush();

    expect(said()).toBe(full);
    expect(button().disabled).toBe(true);
  });
});

describe("what the popup can do", () => {
  it("sends_one_request_for_two_quick_presses", async () => {
    const answerFor = holdAnswers(ADD);
    await open();

    button().click();
    button().click();
    await flush();
    expect(button().disabled).toBe(true);
    button().click();
    await flush();

    expect(sent(ADD)).toHaveLength(1);
    answerFor("work", "added");
    await flush();
    expect(sent(ADD)).toHaveLength(1);
  });

  it("has_no_control_but_the_choice_and_the_button", async () => {
    chrome.answers.set(SESSION, () => ({
      type: SESSION,
      status: "session",
      session: {
        phase: "focus",
        cycle: 2,
        cycles: 4,
        remainingMs: 872_000,
        asOf: NOW,
        paused: false,
      },
    }));
    await open();
    await press();
    await flush(3_000);

    const tags = controls()
      .filter((one) => one.closest("[hidden]") === null)
      .map((one) => one.tagName.toLowerCase());
    expect(tags.sort()).toEqual(["button", "select"]);
    const types = new Set(
      chrome.sent.map((one) => (one as { type: unknown }).type),
    );
    expect([...types].sort()).toEqual([ADD, LISTS, CHECK, SESSION].sort());
  });

  it("sends_only_the_host_never_the_address", async () => {
    visit(
      "https://zq-user:zq-password@news.example/zq-path?token=zq-query#zq-hash",
    );
    await open();
    await choose("play");
    await press();

    expect(sent(ADD)).toHaveLength(1);
    expect(JSON.stringify(chrome.sent)).not.toMatch(/zq-/);
    expect(document.documentElement.outerHTML).not.toMatch(/zq-/);
  });

  it("shows_the_name_of_a_blocklist_as_text_never_as_markup", async () => {
    const name = '<img src=x onerror="alert(1)"><b>Work</b>';
    answerLists([{ id: "work", name }]);
    const guard = new MarkupGuard();
    guard.install();
    try {
      await open();
      await press();

      expect(guard.violations).toEqual([]);
    } finally {
      guard.uninstall();
    }
    expect(chooser().options[0]?.textContent).toBe(name);
    expect(document.querySelector("img, b")).toBeNull();
  });
});

describe("its text", () => {
  it("takes_its_text_from_the_locales", async () => {
    const words = () =>
      withoutSentinels(visible().replaceAll("news.example", ""));
    for (const result of ["can_add", "not_found", "invalid", ...REASONS]) {
      await saidFor(result);
      expect(words(), result).not.toMatch(/\p{L}/u);
    }
    answerCheck("can_add");
    await open();
    await press();
    expect(words()).not.toMatch(/\p{L}/u);
    for (const lists of [[], null]) {
      answerLists(lists);
      await open();
      expect(words()).not.toMatch(/\p{L}/u);
    }
    visit(undefined);
    await open();
    expect(words()).not.toMatch(/\p{L}/u);

    const here = dirname(fileURLToPath(import.meta.url));
    for (const locale of ["en", "es"]) {
      const path = join(here, `../../src/_locales/${locale}/messages.json`);
      const messages = JSON.parse(readFileSync(path, "utf-8")) as object;
      for (const key of chrome.keys) {
        expect(messages, `${locale} ${key}`).toHaveProperty(key);
      }
    }
  });
});
