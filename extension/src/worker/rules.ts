// SPDX-License-Identifier: MIT OR Apache-2.0

// The dynamic `declarativeNetRequest` rules that enforce a blocklist, and the
// one place that writes them.
//
// Every request a target matches is redirected to the block page, with the
// scheme and host of the request in the page's `url` parameter, so that the
// page names the site that was blocked (T-4.4's `blockedHost`); never its
// path. The host comes from the request itself, through `regexSubstitution`,
// because a rule for `reddit.com` also catches `old.reddit.com`.
//
// Chrome allows 1,000 regex rules at most, and an update with one rule it
// refuses changes nothing, so:
//
// - The domains and IPv4 addresses that a target blocks whole share one rule
//   (`requestDomains` covers each with its subdomains, by whole labels). An
//   IPv6 address, and the IPv4-mapped form of an IPv4 address, which must
//   match exactly, get one regex rule each.
// - The targets with the same path share one regex rule (path-regex.ts).
//   Before it is used, the browser is asked whether it takes the regex; if
//   it does not, the target falls back to a shorter part of its path, and in
//   the end to its whole host: it blocks more, never less.
// - Exceptions are `allow` rules at a higher priority, so that they win over
//   every target, for pages and frames alike, and never block on their own.
//   One the browser would not take is left out: it exempts nothing.
// - Any host with trailing dots (`reddit.com.`), which `requestDomains` does
//   not cover, is first redirected to the same address without them, which
//   the rules then judge again, as the core ignores those dots. That rule
//   only exists while something is blocked.
//
// So each target needs at most one regex rule, and each exception too: at
// most about 700 for the core's 500 targets and 200 exceptions.

import type { DynamicRule, ExistingRule, ResourceType, WorkerApi } from "./api";
import {
  escapeRegex,
  exceptionPathRegex,
  pathPrefix,
  segmentCount,
  targetPathRegex,
} from "./path-regex";
import { type SiteHost, isAmbiguousPath, readSitePattern } from "./patterns";

/** Pages, frames and plugin objects: what a person sees. Images pass. */
const RESOURCE_TYPES: ResourceType[] = ["main_frame", "sub_frame", "object"];

/** The priority of the rules that block. */
const BLOCK_PRIORITY = 1;

/** The priority of exceptions, above every target. */
const EXCEPTION_PRIORITY = 2;

/** The priority of the rule that removes a host's trailing dots, first. */
const TRAILING_DOTS_PRIORITY = 3;

/**
 * The start of every address: its scheme (`\1`) and, skipping any user info,
 * its host with any port (`\2`).
 */
const SCHEME_AND_HOST = "^(https?://)(?:[^/?#]*@)?([^/?#]*)";

/**
 * Matches every http(s) address. It must match every request its rule's
 * other conditions select: a rule whose regex did not match would let the
 * request through.
 */
const ANY_HOST = `${SCHEME_AND_HOST}.*$`;

/**
 * An address whose host ends in dots, capturing the scheme (`\1`), the host
 * without them (`\2`) and the rest (`\3`); user info is dropped.
 */
const TRAILING_DOTS =
  "^(https?://)(?:[^/?#]*@)?([^/?#:]*[^/?#:.])\\.+((?::[0-9]*)?(?:[/?].*)?)$";

/** The block page, as `runtime.getURL` names it. */
export const BLOCK_PAGE_PATH = "block-page/index.html";

/** The parts of a blocklist that the rules enforce. */
export interface SiteList {
  /** The patterns of its site targets, unchecked. */
  sitePatterns: readonly string[];
  /** Its exceptions, unchecked. */
  exceptions: readonly string[];
}

/**
 * Whether the browser takes a regex: `declarativeNetRequest.isRegexSupported`
 * with the rules' options. Never rejects.
 */
export type RegexCheck = (
  regex: string,
  capturing: boolean,
) => Promise<boolean>;

/** How many answers {@link regexChecker} keeps before it starts over. */
const CHECK_CACHE_SIZE = 4_096;

/**
 * A {@link RegexCheck} that asks the browser once per regex. A regex it
 * cannot check counts as refused, which only makes a target block more or an
 * exception exempt nothing.
 */
export function regexChecker(
  dnr: WorkerApi["declarativeNetRequest"],
): RegexCheck {
  const answers = new Map<string, Promise<boolean>>();
  return (regex, capturing) => {
    const key = `${String(capturing)} ${regex}`;
    let answer = answers.get(key);
    if (answer === undefined) {
      if (answers.size >= CHECK_CACHE_SIZE) {
        answers.clear();
      }
      answer = dnr
        .isRegexSupported({
          regex,
          isCaseSensitive: false,
          requireCapturing: capturing,
        })
        .then((result) => result.isSupported)
        .catch(() => false);
      answers.set(key, answer);
    }
    return answer;
  };
}

/** The hosts of the patterns that share one path. */
interface HostGroup {
  /** Domains, for `requestDomains`. */
  domains: Set<string>;
  /** IP addresses, matched by the regex: an IPv4 one in both its forms. */
  addresses: Map<string, SiteHost>;
}

/** Patterns sorted by what their rules need. */
class Sites {
  /** Domains and IPv4 addresses covered whole. */
  readonly domains = new Set<string>();
  /** IPv6 hosts, and IPv4-mapped forms, covered whole, in brackets. */
  readonly exactHosts = new Set<string>();
  /** The hosts of the patterns with a path, by path. */
  readonly byPath = new Map<string, HostGroup>();

  add(host: SiteHost, path: string): void {
    if (path === "") {
      this.addHost(host);
      return;
    }
    let group = this.byPath.get(path);
    if (group === undefined) {
      group = { domains: new Set(), addresses: new Map() };
      this.byPath.set(path, group);
    }
    if (host.kind === "domain") {
      group.domains.add(host.name);
    } else {
      group.addresses.set(host.address, host);
    }
  }

  /** Covers `host` whole. */
  addHost(host: SiteHost): void {
    if (host.kind === "domain") {
      this.domains.add(host.name);
    } else if (host.kind === "ipv4") {
      this.domains.add(host.address);
      this.exactHosts.add(mappedForm(host.address));
    } else {
      this.exactHosts.add(host.address);
    }
  }
}

/** Every form of the IP addresses of a group in a URL. */
function addressForms(addresses: ReadonlyMap<string, SiteHost>): string[] {
  return [...addresses.keys()].flatMap((address) =>
    address.startsWith("[") ? [address] : [address, mappedForm(address)],
  );
}

/**
 * `127.0.0.1` as the IPv4-mapped IPv6 address WHATWG writes:
 * `[::ffff:7f00:1]`. keitora-core reads both as the same host.
 */
function mappedForm(address: string): string {
  const [a = 0, b = 0, c = 0, d = 0] = address.split(".").map(Number);
  const groups = [(a << 8) | b, (c << 8) | d].map((group) =>
    group.toString(16),
  );
  return `[::ffff:${groups.join(":")}]`;
}

/**
 * The start of an address whose host is one of the IP `addresses`, with any
 * port, capturing the scheme and the host like {@link SCHEME_AND_HOST} with
 * `capture`.
 */
function exactHostStart(
  addresses: readonly string[],
  capture: boolean,
): string {
  const escaped = addresses.map((address) => escapeRegex(address)).sort();
  const hosts = `(?:${escaped.join("|")})(?::[0-9]*)?`;
  return capture
    ? `^(https?://)(?:[^/?#]*@)?(${hosts})`
    : `^https?://(?:[^/?#]*@)?${hosts}`;
}

/** Collects the rules of one rule set, numbering them from 1. */
class RuleList {
  readonly rules: DynamicRule[] = [];

  constructor(private readonly blockPageUrl: string) {}

  /** A rule that redirects what it matches to the block page. */
  block(condition: DynamicRule["condition"]): void {
    this.add(
      BLOCK_PRIORITY,
      {
        type: "redirect",
        redirect: { regexSubstitution: `${this.blockPageUrl}?url=\\1\\2` },
      },
      condition,
    );
  }

  /** A rule that lets what it matches through, whatever blocks it. */
  allow(condition: DynamicRule["condition"]): void {
    this.add(EXCEPTION_PRIORITY, { type: "allow" }, condition);
  }

  /** The rule that sends a host with trailing dots to the host without. */
  trimTrailingDots(): void {
    this.add(
      TRAILING_DOTS_PRIORITY,
      {
        type: "redirect",
        redirect: { regexSubstitution: "\\1\\2\\3" },
      },
      { regexFilter: TRAILING_DOTS },
    );
  }

  private add(
    priority: number,
    action: DynamicRule["action"],
    condition: DynamicRule["condition"],
  ): void {
    this.rules.push({
      id: this.rules.length + 1,
      priority,
      action,
      condition: { ...condition, resourceTypes: [...RESOURCE_TYPES] },
    });
  }
}

/**
 * The regex of a target rule for `path` after `start`, or of a shorter part
 * of the path, the longest the browser takes; `null` if it takes none.
 */
async function targetRegex(
  start: string,
  path: string,
  isSupported: RegexCheck,
): Promise<string | null> {
  for (let count = segmentCount(path); count > 0; count -= 1) {
    const regex = `${start}${targetPathRegex(pathPrefix(path, count))}`;
    if (await isSupported(regex, true)) {
      return regex;
    }
  }
  return null;
}

/**
 * The regex of an exception rule for `path` after `start`, without the
 * encoded forms of its characters if the browser does not take it with
 * them; `null` if it takes neither.
 */
async function exceptionRegex(
  start: string,
  path: string,
  isSupported: RegexCheck,
): Promise<string | null> {
  for (const encodedForms of [true, false]) {
    const regex = `${start}${exceptionPathRegex(path, encodedForms)}`;
    if (await isSupported(regex, false)) {
      return regex;
    }
  }
  return null;
}

/** The regexes of the rules for the patterns with one path. */
interface PathRegexes {
  /** The hosts of those patterns. */
  group: HostGroup;
  /** The regex for its domains, `null` if none or none the browser takes. */
  domains: string | null;
  /** The regex for its IP addresses, likewise. */
  addresses: string | null;
}

/**
 * Builds the regexes of the patterns with a path, one path at a time.
 *
 * @param capture whether the regexes capture the scheme and the host.
 * @param regexFor the regex for a path after the start of an address.
 */
function pathRegexes(
  sites: Sites,
  capture: boolean,
  regexFor: (start: string, path: string) => Promise<string | null>,
): Promise<PathRegexes[]> {
  const anyHost = capture ? SCHEME_AND_HOST : "^https?://(?:[^/?#]*@)?[^/?#]*";
  return Promise.all(
    [...sites.byPath].map(async ([path, group]) => ({
      group,
      domains: group.domains.size === 0 ? null : await regexFor(anyHost, path),
      addresses:
        group.addresses.size === 0
          ? null
          : await regexFor(
              exactHostStart(addressForms(group.addresses), capture),
              path,
            ),
    })),
  );
}

/** Reads the usable patterns of a list. */
function readSites(patterns: readonly string[], exceptions: boolean): Sites {
  const sites = new Sites();
  for (const pattern of patterns) {
    const site = readSitePattern(pattern);
    // An exception with an ambiguous path never applies (the core's rule).
    if (site !== null && !(exceptions && isAmbiguousPath(site.path))) {
      sites.add(site.host, site.path);
    }
  }
  return sites;
}

/**
 * Adds the rules of `sites`, with `add`: one for the domains and IPv4
 * addresses covered whole, one for each exact host, and one for each regex of
 * `paths`.
 *
 * @param anyHost the regex of the rule for the domains, if one is needed.
 */
function addRules(
  add: (condition: DynamicRule["condition"]) => void,
  sites: Sites,
  paths: readonly PathRegexes[],
  capture: boolean,
  anyHost?: string,
): void {
  if (sites.domains.size > 0) {
    const requestDomains = [...sites.domains].sort();
    add(
      anyHost === undefined
        ? { requestDomains }
        : { requestDomains, regexFilter: anyHost },
    );
  }
  for (const host of [...sites.exactHosts].sort()) {
    add({ regexFilter: `${exactHostStart([host], capture)}[/?#].*$` });
  }
  for (const { group, domains, addresses } of paths) {
    if (domains !== null) {
      add({
        requestDomains: [...group.domains].sort(),
        regexFilter: domains,
        isUrlFilterCaseSensitive: false,
      });
    }
    if (addresses !== null) {
      add({ regexFilter: addresses, isUrlFilterCaseSensitive: false });
    }
  }
}

/**
 * Builds the rules that enforce `list`, with ids from 1, or none if none of
 * its targets is usable. Patterns keitora-core could not use are skipped, and
 * so is an exception with an ambiguous path, which could never apply.
 *
 * @param blockPageUrl the block page's full address, from `runtime.getURL`.
 * @param isSupported asked about every regex built from a path.
 */
export async function blockingRules(
  list: SiteList,
  blockPageUrl: string,
  isSupported: RegexCheck,
): Promise<DynamicRule[]> {
  const targets = readSites(list.sitePatterns, false);
  const exceptions = readSites(list.exceptions, true);
  const [targetPaths, exceptionPaths] = await Promise.all([
    pathRegexes(targets, true, (start, path) =>
      targetRegex(start, path, isSupported),
    ),
    pathRegexes(exceptions, false, (start, path) =>
      exceptionRegex(start, path, isSupported),
    ),
  ]);
  // A target whose path makes no regex the browser takes blocks its host.
  for (const { group, domains, addresses } of targetPaths) {
    if (domains === null) {
      for (const name of group.domains) {
        targets.addHost({ kind: "domain", name });
      }
    }
    if (addresses === null) {
      for (const host of group.addresses.values()) {
        targets.addHost(host);
      }
    }
  }

  const rules = new RuleList(blockPageUrl);
  addRules(
    (condition) => {
      rules.block(condition);
    },
    targets,
    targetPaths,
    true,
    ANY_HOST,
  );
  if (rules.rules.length === 0) {
    return [];
  }
  addRules(
    (condition) => {
      rules.allow(condition);
    },
    exceptions,
    exceptionPaths,
    false,
  );
  rules.trimTrailingDots();
  return rules.rules;
}

/** The wait before trying again an update the browser failed. */
export const FIRST_RULE_RETRY_MS = 1_000;

/** The longest wait between two updates that keep failing. */
export const MAX_RULE_RETRY_MS = 30_000;

/**
 * Keeps the extension's dynamic rules equal to the latest rule set it is
 * given. Each change is one `updateDynamicRules` call that removes every
 * existing rule and adds the new ones, which Chrome applies atomically: there
 * is never a moment with no rule in place, and an update Chrome refuses
 * leaves the previous rules as they were. Changes are applied one at a time,
 * and a change that arrives during an update replaces any still waiting. A
 * rule set equal to the one this object last applied is not written again.
 * A failed update is tried again after 1 s, then a wait that doubles up to
 * 30 s, until it succeeds or a newer rule set replaces it.
 */
export class RuleSync {
  /** The rule set still to apply, if any, perhaps still being built. */
  private wanted: Promise<DynamicRule[]> | null = null;
  /** Whether {@link flush} is running. */
  private busy = false;
  /** The last rule set applied, as JSON; `null` before the first. */
  private applied: string | null = null;
  /** The next try of a failed update. */
  private retry: ReturnType<typeof setTimeout> | null = null;
  /** The wait before that try. */
  private retryMs = FIRST_RULE_RETRY_MS;

  constructor(private readonly dnr: WorkerApi["declarativeNetRequest"]) {}

  /**
   * Makes `rules` the extension's dynamic rules, soon. A promise that
   * rejects changes nothing.
   */
  apply(rules: DynamicRule[] | Promise<DynamicRule[]>): void {
    if (this.retry !== null) {
      clearTimeout(this.retry);
      this.retry = null;
    }
    this.wanted = Promise.resolve(rules);
    if (!this.busy) {
      void this.flush();
    }
  }

  private async flush(): Promise<void> {
    this.busy = true;
    try {
      while (this.wanted !== null) {
        const pending = this.wanted;
        this.wanted = null;
        let next: DynamicRule[];
        try {
          next = await pending;
        } catch {
          continue;
        }
        if (this.wanted !== null) {
          // A newer rule set came while this one was being built.
          continue;
        }
        if (await this.replace(next)) {
          this.retryMs = FIRST_RULE_RETRY_MS;
        } else if (this.wanted === null) {
          this.tryAgain(next);
        }
      }
    } finally {
      this.busy = false;
    }
  }

  /** Applies `rules` again later, unless a newer set comes first. */
  private tryAgain(rules: DynamicRule[]): void {
    const wait = this.retryMs;
    this.retryMs = Math.min(this.retryMs * 2, MAX_RULE_RETRY_MS);
    this.retry = setTimeout(() => {
      this.retry = null;
      this.apply(rules);
    }, wait);
  }

  /** Writes `next`; returns whether the rules in place are now `next`. */
  private async replace(next: DynamicRule[]): Promise<boolean> {
    const json = JSON.stringify(next);
    if (json === this.applied) {
      return true;
    }
    try {
      const current: ExistingRule[] = await this.dnr.getDynamicRules();
      if (current.length === 0 && next.length === 0) {
        this.applied = json;
        return true;
      }
      await this.dnr.updateDynamicRules({
        removeRuleIds: current.map((rule) => rule.id),
        addRules: next,
      });
      this.applied = json;
      return true;
    } catch (error) {
      // Chrome changed nothing: the rules in place stay, which fails closed.
      console.warn("Keitora: the blocking rules could not be updated", error);
      return false;
    }
  }
}
