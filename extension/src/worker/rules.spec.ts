// SPDX-License-Identifier: MIT OR Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

import type { DynamicRule, WorkerApi } from "./api";
import {
  FIRST_RULE_RETRY_MS,
  MAX_RULE_RETRY_MS,
  type RegexCheck,
  RuleSync,
  blockingRules,
  regexChecker,
} from "./rules";

const PAGE = "chrome-extension://abc/block-page/index.html";

/** Takes every regex, as a browser without limits would. */
const anyRegex = () => Promise.resolve(true);

/** Builds the rules of a list of these targets and exceptions. */
function rulesFor(
  sitePatterns: string[],
  exceptions: string[] = [],
  isSupported: RegexCheck = anyRegex,
): Promise<DynamicRule[]> {
  return blockingRules({ sitePatterns, exceptions }, PAGE, isSupported);
}

/** What `regexSubstitution` makes of `url`, as Chrome applies it. */
function redirect(rule: DynamicRule, url: string): string | null {
  const regex = new RegExp(rule.condition.regexFilter ?? "", "i");
  if (rule.action.type !== "redirect" || !regex.test(url)) {
    return null;
  }
  return url.replace(
    regex,
    rule.action.redirect.regexSubstitution.replace(/\\([0-9])/g, "$$$1"),
  );
}

describe("blockingRules", () => {
  it("puts every domain and IPv4 address blocked whole in one rule", async () => {
    const rules = await rulesFor([
      "youtube.com",
      "reddit.com",
      "*.reddit.com",
      "127.0.0.1",
    ]);

    expect(rules[0]).toMatchObject({
      id: 1,
      priority: 1,
      action: { type: "redirect" },
      condition: {
        requestDomains: ["127.0.0.1", "reddit.com", "youtube.com"],
        resourceTypes: ["main_frame", "sub_frame", "object"],
      },
    });
    expect(rules.map((rule) => rule.id)).toEqual([1, 2, 3]);
  });

  it("names the request's scheme and host, with no user info or path", async () => {
    const [rule] = await rulesFor(["reddit.com"]);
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

  it("matches an IPv6 address exactly, also in the IPv4-mapped form", async () => {
    const rules = await rulesFor(["[::1]", "10.0.0.1"]);
    const exact = rules.slice(1, 3);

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

  it("shares one rule among the targets with the same path", async () => {
    const rules = await rulesFor([
      "youtube.com/shorts",
      "m.example/Shorts/",
      "reddit.com/r/all",
    ]);
    const paths = rules.filter((rule) => rule.condition.requestDomains);

    expect(paths.map((rule) => rule.condition.requestDomains)).toEqual([
      ["m.example", "youtube.com"],
      ["reddit.com"],
    ]);
    expect(paths[0]?.condition.isUrlFilterCaseSensitive).toBe(false);
    expect(
      paths[0] && redirect(paths[0], "https://www.youtube.com/shorts/1?t=2"),
    ).toBe(`${PAGE}?url=https://www.youtube.com`);
  });

  it("falls back to a shorter path, then the whole host, for a regex the browser refuses", async () => {
    const short = (regex: string) =>
      Promise.resolve(!regex.includes("(?:c|%[46]3)"));

    const rules = await rulesFor(["a.example/b/c", "d.example/c"], [], short);

    const prefixRule = rules.find(
      (rule) => rule.condition.requestDomains?.[0] === "a.example",
    );
    expect(prefixRule?.condition.regexFilter).toContain("(?:b|%[46]2)");
    expect(rules[0]?.condition).toMatchObject({
      requestDomains: ["d.example"],
      regexFilter: "^(https?://)(?:[^/?#]*@)?([^/?#]*).*$",
    });
  });

  it("falls back to the exact host rules for an IP address with a path", async () => {
    const rules = await rulesFor(["10.0.0.1/admin"], [], () =>
      Promise.resolve(false),
    );

    expect(rules.map((rule) => rule.condition.requestDomains)).toEqual([
      ["10.0.0.1"],
      undefined,
      undefined,
    ]);
    expect(rules[1]?.condition.regexFilter).toContain("ffff:a00:1");
  });

  it("allows exceptions at a higher priority, and leaves out those the browser refuses", async () => {
    const rules = await rulesFor(
      ["reddit.com"],
      [
        "old.reddit.com",
        "[::1]",
        "reddit.com/r/rust",
        "reddit.com/r/" + "a".repeat(300),
      ],
      (regex) => Promise.resolve(regex.length < 1_000),
    );
    const allowed = rules.filter((rule) => rule.action.type === "allow");

    expect(allowed.map((rule) => rule.priority)).toEqual([2, 2, 2, 2]);
    expect(allowed[0]?.condition).toEqual({
      requestDomains: ["old.reddit.com"],
      resourceTypes: ["main_frame", "sub_frame", "object"],
    });
    // The long path's literal form fits; its encoded forms did not.
    expect(allowed.at(-1)?.condition.regexFilter).toContain("/aaaa");
  });

  it("skips an exception with an ambiguous path, which never applies", async () => {
    const rules = await rulesFor(
      ["reddit.com"],
      ["reddit.com/a;b", "reddit.com//a"],
    );

    expect(rules.some((rule) => rule.action.type === "allow")).toBe(false);
  });

  it("removes a host's trailing dots before anything else", async () => {
    const rules = await rulesFor(["reddit.com"]);
    const trim = rules.at(-1);
    if (trim === undefined) {
      throw new Error("no rule");
    }

    expect(trim.priority).toBe(3);
    expect(redirect(trim, "https://u:p@old.reddit.com..:8080/a?b")).toBe(
      "https://old.reddit.com:8080/a?b",
    );
    expect(redirect(trim, "https://reddit.com/a.")).toBe(null);
    expect(redirect(trim, "https://.../")).toBe(null);
  });

  it("writes no rule for a list with no usable target", async () => {
    expect(await rulesFor(["", "a..b"], ["old.reddit.com"])).toEqual([]);
  });
});

describe("regexChecker", () => {
  it("asks the browser once per regex, and counts a failure as refused", async () => {
    const isRegexSupported = vi
      .fn()
      .mockResolvedValueOnce({ isSupported: true })
      .mockRejectedValueOnce(new Error("gone"));
    const check = regexChecker({
      isRegexSupported,
    } as unknown as WorkerApi["declarativeNetRequest"]);

    expect(await check("^a", true)).toBe(true);
    expect(await check("^a", true)).toBe(true);
    expect(await check("^b", false)).toBe(false);
    expect(isRegexSupported).toHaveBeenCalledTimes(2);
    expect(isRegexSupported).toHaveBeenCalledWith({
      regex: "^b",
      isCaseSensitive: false,
      requireCapturing: false,
    });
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
    isRegexSupported: vi.fn(() => Promise.resolve({ isSupported: true })),
  };
  return { dnr, updates };
}

async function flush(): Promise<void> {
  for (let round = 0; round < 10; round += 1) {
    await Promise.resolve();
  }
}

describe("RuleSync", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  const a = rulesFor(["a.example"]);
  const b = rulesFor(["b.example"]);
  const c = rulesFor(["c.example"]);

  it("replaces every existing rule in one update", async () => {
    const { dnr, updates } = fakeDnr([3, 7]);

    new RuleSync(dnr).apply(a);
    await flush();

    expect(updates).toEqual([{ removeRuleIds: [3, 7], addRules: await a }]);
  });

  it("does not call the browser to remove rules that are not there", async () => {
    const { dnr } = fakeDnr();

    new RuleSync(dnr).apply([]);
    await flush();

    expect(dnr.updateDynamicRules).not.toHaveBeenCalled();
  });

  it("applies only the latest of the changes made during an update", async () => {
    const { dnr, updates } = fakeDnr();
    let finishUpdate: () => void = () => undefined;
    vi.mocked(dnr.updateDynamicRules).mockImplementationOnce((options) => {
      updates.push(options);
      return new Promise((resolve) => (finishUpdate = resolve));
    });
    const sync = new RuleSync(dnr);

    sync.apply(a);
    await flush();
    sync.apply(b);
    sync.apply(c);
    finishUpdate();
    await flush();

    expect(updates.map((update) => update.addRules)).toEqual([
      await a,
      await c,
    ]);
  });

  it("never applies a rule set still being built once a newer one is given", async () => {
    const { dnr, updates } = fakeDnr();
    const sync = new RuleSync(dnr);
    let finish: (rules: DynamicRule[]) => void = () => undefined;

    sync.apply(new Promise((resolve) => (finish = resolve)));
    sync.apply(b);
    finish(await a);
    await flush();

    expect(updates.map((update) => update.addRules)).toEqual([await b]);
  });

  it("does not write the rule set it last applied again", async () => {
    const { dnr, updates } = fakeDnr([3]);
    const sync = new RuleSync(dnr);

    sync.apply(a);
    await flush();
    sync.apply(rulesFor(["a.example"]));
    await flush();

    expect(updates).toHaveLength(1);
  });

  it("tries a failed update again, with a growing wait", async () => {
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const { dnr, updates } = fakeDnr();
    vi.mocked(dnr.updateDynamicRules).mockRejectedValue(new Error("no"));
    const sync = new RuleSync(dnr);

    sync.apply(a);
    await vi.advanceTimersByTimeAsync(0);
    expect(dnr.updateDynamicRules).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(FIRST_RULE_RETRY_MS);
    expect(dnr.updateDynamicRules).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(FIRST_RULE_RETRY_MS);
    expect(dnr.updateDynamicRules).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(10 * MAX_RULE_RETRY_MS);
    expect(vi.mocked(dnr.updateDynamicRules).mock.calls.length).toBeLessThan(
      20,
    );

    vi.mocked(dnr.updateDynamicRules).mockReset();
    vi.mocked(dnr.updateDynamicRules).mockImplementation((options) => {
      updates.push(options);
      return Promise.resolve();
    });
    await vi.advanceTimersByTimeAsync(MAX_RULE_RETRY_MS);
    expect(updates.map((update) => update.addRules)).toEqual([await a]);

    await vi.advanceTimersByTimeAsync(10 * MAX_RULE_RETRY_MS);
    expect(updates).toHaveLength(1);
  });

  it("drops a rule set whose building failed, keeping the rules in place", async () => {
    const { dnr } = fakeDnr([3]);

    new RuleSync(dnr).apply(Promise.reject(new Error("no")));
    await flush();

    expect(dnr.updateDynamicRules).not.toHaveBeenCalled();
  });
});
