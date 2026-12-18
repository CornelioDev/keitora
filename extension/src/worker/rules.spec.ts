// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it, vi } from "vitest";

import type { RedirectRule, WorkerApi } from "./api";
import { RuleSync, redirectRules } from "./rules";

const PAGE = "chrome-extension://abc/block-page/index.html";

/** What `regexSubstitution` makes of `url`, as Chrome applies it. */
function redirect(rule: RedirectRule, url: string): string | null {
  const regex = new RegExp(rule.condition.regexFilter, "i");
  if (!regex.test(url)) {
    return null;
  }
  return url.replace(
    regex,
    rule.action.redirect.regexSubstitution.replace(/\\([0-9])/g, "$$$1"),
  );
}

describe("redirectRules", () => {
  it("puts every domain and IPv4 address in one rule", () => {
    const rules = redirectRules(
      ["youtube.com", "reddit.com", "*.reddit.com", "127.0.0.1"],
      PAGE,
    );

    expect(rules[0]).toMatchObject({
      id: 1,
      priority: 1,
      action: { type: "redirect" },
      condition: {
        requestDomains: ["127.0.0.1", "reddit.com", "youtube.com"],
        resourceTypes: ["main_frame", "sub_frame"],
      },
    });
    expect(rules.map((rule) => rule.id)).toEqual([1, 2]);
  });

  it("names the request's scheme and host, with no user info or path", () => {
    const [rule] = redirectRules(["reddit.com"], PAGE);
    if (rule === undefined) {
      throw new Error("no rule");
    }

    expect(redirect(rule, "https://old.reddit.com/r/rust?x=1&y=2")).toBe(
      `${PAGE}?url=https://old.reddit.com`,
    );
    expect(redirect(rule, "http://me:secret@reddit.com:8080/a")).toBe(
      `${PAGE}?url=http://reddit.com:8080`,
    );
  });

  it("matches an IPv6 address exactly, also in the IPv4-mapped form", () => {
    const rules = redirectRules(["[::1]", "10.0.0.1"], PAGE);
    const exact = rules.slice(1);

    expect(exact.map((rule) => rule.condition.requestDomains)).toEqual([
      undefined,
      undefined,
    ]);
    const blocked = (url: string) =>
      exact.map((rule) => redirect(rule, url)).find((to) => to !== null) ??
      null;
    expect(blocked("http://[::1]/")).toBe(`${PAGE}?url=http://[::1]`);
    expect(blocked("http://[::1]:8080/x")).toBe(
      `${PAGE}?url=http://[::1]:8080`,
    );
    expect(blocked("http://[::ffff:a00:1]/")).toBe(
      `${PAGE}?url=http://[::ffff:a00:1]`,
    );
    expect(blocked("http://[::12]/")).toBe(null);
  });

  it("leaves out unusable patterns and those with a path", () => {
    expect(redirectRules(["", "youtube.com/shorts", "a..b"], PAGE)).toEqual([]);
  });
});

type Update = Parameters<
  WorkerApi["declarativeNetRequest"]["updateDynamicRules"]
>[0];

function fakeDnr(initial: number[] = []) {
  let ids = [...initial];
  const updates: Update[] = [];
  const dnr: WorkerApi["declarativeNetRequest"] = {
    getDynamicRules: vi.fn(() => Promise.resolve(ids.map((id) => ({ id })))),
    updateDynamicRules: vi.fn((options: Update) => {
      updates.push(options);
      ids = (options.addRules ?? []).map((rule) => rule.id);
      return Promise.resolve();
    }),
  };
  return { dnr, updates };
}

async function flush(): Promise<void> {
  for (let round = 0; round < 10; round += 1) {
    await Promise.resolve();
  }
}

describe("RuleSync", () => {
  const RULES = redirectRules(["reddit.com"], PAGE);

  it("replaces every existing rule in one update", async () => {
    const { dnr, updates } = fakeDnr([3, 7]);

    new RuleSync(dnr).apply(RULES);
    await flush();

    expect(updates).toEqual([{ removeRuleIds: [3, 7], addRules: RULES }]);
  });

  it("does not call the browser to remove rules that are not there", async () => {
    const { dnr } = fakeDnr();

    new RuleSync(dnr).apply([]);
    await flush();

    expect(dnr.updateDynamicRules).not.toHaveBeenCalled();
  });

  it("applies only the latest of the changes made during an update", async () => {
    const { dnr, updates } = fakeDnr();
    const sync = new RuleSync(dnr);

    sync.apply(RULES);
    sync.apply(redirectRules(["a.example"], PAGE));
    sync.apply(redirectRules(["b.example"], PAGE));
    await flush();

    expect(updates.map((update) => update.addRules)).toEqual([
      RULES,
      redirectRules(["b.example"], PAGE),
    ]);
  });

  it("does not write the rule set it last applied again", async () => {
    const { dnr, updates } = fakeDnr([3]);
    const sync = new RuleSync(dnr);

    sync.apply(RULES);
    await flush();
    sync.apply(redirectRules(["reddit.com"], PAGE));
    await flush();

    expect(updates).toHaveLength(1);
  });

  it("survives an update the browser refuses", async () => {
    const { dnr, updates } = fakeDnr();
    vi.mocked(dnr.updateDynamicRules).mockRejectedValueOnce(new Error("no"));
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const sync = new RuleSync(dnr);

    sync.apply(RULES);
    await flush();
    sync.apply(RULES);
    await flush();

    expect(warn).toHaveBeenCalledOnce();
    expect(updates).toHaveLength(1);
    warn.mockRestore();
  });
});
