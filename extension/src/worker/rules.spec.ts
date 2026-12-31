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
  if (
    rule.action.type !== "redirect" ||
    !("regexSubstitution" in rule.action.redirect) ||
    !regex.test(url)
  ) {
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

  it("matches an IPv6 address exactly, and sends an IPv4-mapped one to its IPv4 form", async () => {
    const rules = await rulesFor(["[::1]", "10.0.0.1"]);
    const [, exact, mapped] = rules;
    if (exact === undefined || mapped === undefined) {
      throw new Error("no rule");
    }

    expect(redirect(exact, "http://[::1]:8080/x")).toBe(
      `${PAGE}?url=http://[::1]:8080`,
    );
    expect(redirect(exact, "http://[::12]/")).toBe(null);
    expect(mapped.priority).toBe(3);
    expect(redirect(mapped, "http://u@[::ffff:a00:1]:81/x?y")).toBe(
      "http://10.0.0.1:81/x?y",
    );
    expect(redirect(mapped, "http://[::ffff:a00:2]/")).toBe(null);
  });

  it("shares one exact rule among the bare domains with as many labels", async () => {
    const rules = await rulesFor([
      "www.reddit.com",
      "www.a.example",
      "www.bbc.co.uk",
    ]);
    const [whole, two, three] = rules;
    if (two === undefined || three === undefined) {
      throw new Error("no rule");
    }

    expect(rules).toHaveLength(4);
    expect(whole?.condition.requestDomains).toEqual([
      "www.a.example",
      "www.bbc.co.uk",
      "www.reddit.com",
    ]);
    expect(two.condition.requestDomains).toEqual(["a.example", "reddit.com"]);
    expect(three.condition.requestDomains).toEqual(["bbc.co.uk"]);
    // The user info is no part of the host, whatever dots it has.
    expect(redirect(two, "http://a.b@reddit.com:81/x.y")).toBe(
      `${PAGE}?url=http://reddit.com:81`,
    );
    expect(redirect(two, "https://old.reddit.com/")).toBe(null);
    expect(redirect(two, "https://a.b@old.reddit.com/@x.y/")).toBe(null);
    expect(redirect(three, "https://bbc.co.uk/")).toBe(
      `${PAGE}?url=https://bbc.co.uk`,
    );
  });

  it("blocks a bare domain exactly, with no regex, if the browser refuses it", async () => {
    const rules = await rulesFor(["www.reddit.com/r/all"], [], () =>
      Promise.resolve(false),
    );

    expect(rules[0]?.condition.requestDomains).toEqual(["www.reddit.com"]);
    expect(rules.slice(1, 3)).toMatchObject(
      ["http", "https"].map((scheme) => ({
        priority: 1,
        action: { redirect: { url: `${PAGE}?url=${scheme}://reddit.com` } },
        condition: {
          requestDomains: ["reddit.com"],
          urlFilter: `|${scheme}://reddit.com^`,
        },
      })),
    );
    expect(rules).toHaveLength(4);
  });

  it("covers no bare domain with a www. exception", async () => {
    const rules = await rulesFor(["reddit.com"], ["www.reddit.com"]);

    expect(
      rules
        .filter((rule) => rule.action.type === "allow")
        .map((rule) => rule.condition.requestDomains),
    ).toEqual([["www.reddit.com"]]);
  });

  it("shares the rules of a path among its hosts, and blankets among all", async () => {
    const rules = await rulesFor([
      "youtube.com/shorts",
      "m.example/Shorts/",
      "reddit.com/r/all",
    ]);
    const domains = rules.map((rule) => rule.condition.requestDomains);

    expect(domains.slice(0, 2)).toEqual(
      Array(2).fill(["m.example", "reddit.com", "youtube.com"]),
    );
    expect(domains.slice(2, 8)).toEqual([
      ...Array(3).fill(["m.example", "youtube.com"]),
      ...Array(3).fill(["reddit.com"]),
    ]);
    for (const rule of rules.slice(0, 8)) {
      expect(rule.condition.isUrlFilterCaseSensitive).toBe(false);
      expect(rule.condition.regexFilter?.length).toBeLessThanOrEqual(120);
    }
    const plain = rules[2];
    expect(
      plain && redirect(plain, "https://www.youtube.com/Shorts/1?t=2"),
    ).toBe(`${PAGE}?url=https://www.youtube.com`);
  });

  it("falls back to a shorter path, then the whole host, for regexes the browser refuses", async () => {
    const refuse = (regex: string) => Promise.resolve(!regex.includes("zzz"));

    const rules = await rulesFor(
      ["a.example/b/zzz", "d.example/zzz"],
      [],
      refuse,
    );

    expect(rules[0]?.condition).toMatchObject({
      requestDomains: ["d.example"],
      regexFilter: "^(https?://)(?:[^/?]*@)?([^/?]*).*$",
    });
    const own = rules.filter(
      (rule) => rule.condition.requestDomains?.join() === "a.example",
    );
    // The plain path `/b`, and three blankets: encoded, empty, ambiguous.
    expect(own.length).toBe(4);
    expect(own.some((rule) => rule.condition.regexFilter?.includes("/b"))).toBe(
      true,
    );
    expect(
      rules.some((rule) => rule.condition.regexFilter?.includes("zzz")),
    ).toBe(false);
  });

  it("blocks an IP address with a path whole when the browser refuses its regexes", async () => {
    const rules = await rulesFor(["10.0.0.1/admin", "[::1]/admin"], [], () =>
      Promise.resolve(false),
    );

    expect(rules.map((rule) => rule.condition.requestDomains)).toEqual([
      ["10.0.0.1"],
      undefined,
      undefined,
      undefined,
    ]);
    expect(rules[1]?.condition.regexFilter).toContain("\\[::1\\]");
  });

  it("gives each path one looser rule when the precise ones would not fit", async () => {
    const paths = Array.from({ length: 400 }, (_, at) => `a.example/p${at}`);

    const rules = await rulesFor(paths);

    const regexes = rules.filter((rule) => rule.condition.regexFilter);
    // One per path, three blankets, the trailing dots.
    expect(regexes.length).toBe(400 + 3 + 1);
    expect(
      rules.find((rule) => rule.condition.regexFilter?.includes("/p7"))
        ?.condition.regexFilter,
    ).toContain("/p7(?:[/?#;%]|$)");
  });

  it("blocks whole hosts once even the looser rules would pass Chrome's limit", async () => {
    const paths = Array.from(
      { length: 500 },
      (_, at) => `10.0.${at >> 8}.${at & 255}/p${at}`,
    );

    const rules = await rulesFor(paths);

    const regexes = rules.filter((rule) => rule.condition.regexFilter);
    expect(regexes.length).toBeLessThanOrEqual(1_000);
    expect(rules[0]?.condition.requestDomains?.length).toBeGreaterThan(0);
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
      (regex) => Promise.resolve(regex.length <= 120),
    );
    const allowed = rules.filter((rule) => rule.action.type === "allow");

    expect(allowed.map((rule) => rule.priority)).toEqual([2, 2, 2]);
    expect(allowed[0]?.condition).toEqual({
      requestDomains: ["old.reddit.com"],
      resourceTypes: ["main_frame", "sub_frame", "object"],
    });
    expect(allowed.at(-1)?.condition).toMatchObject({
      requestDomains: ["reddit.com"],
      isUrlFilterCaseSensitive: false,
    });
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

  it("counts every regex as refused when the browser cannot check it", async () => {
    const missing = regexChecker({} as WorkerApi["declarativeNetRequest"]);
    const throwing = regexChecker({
      isRegexSupported: () => {
        throw new Error("not available");
      },
    } as unknown as WorkerApi["declarativeNetRequest"]);

    expect(await missing("^a", true)).toBe(false);
    expect(await throwing("^a", true)).toBe(false);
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

  it("says that nothing is blocked only once the removal is done", async () => {
    const { dnr } = fakeDnr([3]);
    let finishUpdate: () => void = () => undefined;
    vi.mocked(dnr.updateDynamicRules).mockImplementationOnce(
      () => new Promise((resolve) => (finishUpdate = resolve)),
    );
    const onEmpty = vi.fn();

    new RuleSync(dnr, onEmpty).apply([]);
    await flush();
    expect(onEmpty).not.toHaveBeenCalled();

    finishUpdate();
    await flush();
    expect(onEmpty).toHaveBeenCalledTimes(1);
  });

  it("says it each time there was nothing to remove, never after rules", async () => {
    const { dnr } = fakeDnr();
    const onEmpty = vi.fn();
    const sync = new RuleSync(dnr, onEmpty);

    sync.apply([]);
    await flush();
    sync.apply([]);
    await flush();
    expect(onEmpty).toHaveBeenCalledTimes(2);

    sync.apply(a);
    await flush();
    expect(onEmpty).toHaveBeenCalledTimes(2);
  });

  it("says it after the try that works, and not once newer rules wait", async () => {
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const { dnr } = fakeDnr([3]);
    vi.mocked(dnr.updateDynamicRules).mockRejectedValueOnce(new Error("no"));
    const onEmpty = vi.fn();
    const sync = new RuleSync(dnr, onEmpty);

    sync.apply([]);
    await vi.advanceTimersByTimeAsync(0);
    expect(onEmpty).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(FIRST_RULE_RETRY_MS);
    expect(onEmpty).toHaveBeenCalledTimes(1);

    sync.apply([]);
    sync.apply(a);
    await vi.advanceTimersByTimeAsync(MAX_RULE_RETRY_MS);
    expect(onEmpty).toHaveBeenCalledTimes(1);
  });

  it("drops a rule set whose building failed, keeping the rules in place", async () => {
    const { dnr } = fakeDnr([3]);

    new RuleSync(dnr).apply(Promise.reject(new Error("no")));
    await flush();

    expect(dnr.updateDynamicRules).not.toHaveBeenCalled();
  });
});
