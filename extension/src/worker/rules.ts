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
// Chrome allows 1,000 regex rules, each of at most 2 KB of compiled RE2
// memory (about 120 characters here), and an update with one rule it refuses
// changes nothing, so:
//
// - The domains and IPv4 addresses that a target blocks whole share one rule
//   (`requestDomains` covers each with its subdomains, by whole labels). An
//   IPv6 address, which must match exactly, gets one regex rule.
// - The bare domain of a target `www.x` must match exactly too, not with its
//   subdomains. The bare domains with the same number of labels share one
//   rule: `requestDomains` lets in each with its subdomains, and the regex
//   only hosts with that many labels, which no subdomain has. If the browser
//   refuses the regex, or cannot check it, each gets two `urlFilter` rules
//   instead (`blockExactHost`). With a path, they are a set of hosts of
//   their own, per number of labels, in what follows.
// - The targets with the same path share a few short regex rules, each one
//   part of the core's comparison (path-regex.ts): the path itself, the path
//   before an encoded separator, and a `..` that a lenient reading climbs
//   into it with. Two more rules, for all the hosts that have a path target,
//   block every path with a percent-encoded letter or an empty segment,
//   which are too long to follow exactly. Before a regex is used, the
//   browser is asked whether it takes it; if not, the target falls back to
//   its plain path alone, with every ambiguous path of its hosts blocked,
//   then to a shorter part of its path, and in the end to its whole host: it
//   blocks more, never less. A list whose paths would need more than 1,000
//   regex rules gets one, looser, rule per path, and past that whole hosts.
// - Exceptions are `allow` rules at a higher priority, so that they win over
//   every target, for pages and frames alike, and never block on their own.
//   Each matches only what the core exempts, so whatever the targets block
//   above, an exception lets through only what the core lets through. One
//   the browser would not take is left out: it exempts nothing.
// - Before anything else, a host with trailing dots (`reddit.com.`), which
//   `requestDomains` does not cover, is redirected to the same address
//   without them, and an IPv4-mapped IPv6 address of a target
//   (`[::ffff:7f00:1]`) to its IPv4 form, which the rules then judge again;
//   the core takes both for the same host. These rules only exist while
//   something is blocked.
//
// What no request reaches (a page a site's own service worker serves,
// `history.pushState`, a fragment change) is left to the navigation listener
// (navigation.ts), which judges each top-frame navigation like the core.

import type { DynamicRule, ExistingRule, ResourceType, WorkerApi } from "./api";
import {
  AMBIGUOUS_PATH,
  ANY_CLIMB,
  EMPTY_SEGMENT,
  ENCODED_CHARACTER,
  climbRegex,
  encodedSeparatorRegex,
  escapeRegex,
  exceptionPathRegex,
  loosePathRegex,
  pathPrefix,
  pathRegex,
  plainPathRegex,
  segments,
} from "./path-regex";
import {
  type SiteHost,
  bareDomain,
  isAmbiguousPath,
  readSitePattern,
} from "./patterns";

/** Pages, frames and plugin objects: what a person sees. Images pass. */
const RESOURCE_TYPES: ResourceType[] = ["main_frame", "sub_frame", "object"];

/** The priority of the rules that block. */
const BLOCK_PRIORITY = 1;

/** The priority of exceptions, above every target. */
const EXCEPTION_PRIORITY = 2;

/** The priority of the rules that rewrite a host to its usual form. */
const NORMALIZE_PRIORITY = 3;

/** Chrome's `MAX_NUMBER_OF_REGEX_RULES`. */
const MAX_REGEX_RULES = 1_000;

/**
 * The start of every address: its scheme (`\1`) and, skipping any user info,
 * its host with any port (`\2`).
 */
const ANY_HOST_START = "^(https?://)(?:[^/?]*@)?([^/?]*)";

/**
 * Matches every http(s) address. It must match every request its rule's
 * other conditions select: a rule whose regex did not match would let the
 * request through.
 */
const ANY_HOST = `${ANY_HOST_START}.*$`;

/**
 * The start of an address whose host has exactly `labels` labels, with any
 * port, capturing like {@link ANY_HOST_START}. With `requestDomains` of that
 * many labels, it matches those hosts and none of their subdomains, which
 * have more. It relies on Chrome giving the rules a canonical address, with a
 * `/` after the host and any `@` of the user info encoded, and requiring both
 * conditions of a rule. Dots in the user info don't count as labels, and a
 * trailing dot of the host is gone by then ({@link TRAILING_DOTS}).
 */
function labelsStart(labels: number): string {
  return `^(https?://)(?:[^/?]*@)?((?:[^./?]+\\.){${labels - 1}}[^./?]+)`;
}

/** The start of every address, captured as nothing, for `allow` rules. */
const ANY_HOST_PLAIN = "^https?://[^/?]*";

/**
 * An address whose host ends in dots, capturing the scheme (`\1`), the host
 * without them (`\2`) and the rest (`\3`); user info is dropped.
 */
const TRAILING_DOTS =
  "^(https?://)(?:[^/?]*@)?([^/?#:]*[^/?#:.])\\.+((?::[0-9]*)?(?:[/?].*)?)$";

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
 * cannot check counts as refused (also when `isRegexSupported` is missing or
 * throws), which only makes a target block more or an exception exempt
 * nothing.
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
      answer = askBrowser(dnr, regex, capturing);
      answers.set(key, answer);
    }
    return answer;
  };
}

/** Asks `isRegexSupported` about `regex`; `false` if it cannot answer. */
async function askBrowser(
  dnr: WorkerApi["declarativeNetRequest"],
  regex: string,
  capturing: boolean,
): Promise<boolean> {
  try {
    const result = await dnr.isRegexSupported?.({
      regex,
      isCaseSensitive: false,
      requireCapturing: capturing,
    });
    return result?.isSupported === true;
  } catch {
    return false;
  }
}

/** The usable patterns of a list, sorted by what their rules need. */
class Sites {
  /** Domains and IPv4 addresses covered whole. */
  readonly domains = new Set<string>();
  /** IPv6 addresses covered whole, in brackets. */
  readonly ipv6 = new Set<string>();
  /** Every IPv4 address, with a path or not. */
  readonly ipv4 = new Set<string>();
  /** The domains and IPv4 addresses of the patterns with a path, by path. */
  readonly domainPaths = new Map<string, Set<string>>();
  /** The paths of the IPv6 patterns with a path, by address. */
  readonly ipv6Paths = new Map<string, Set<string>>();
  /** The bare domains of `www.` targets, covered whole but exactly. */
  readonly bareDomains = new Set<string>();
  /** Those of the `www.` targets with a path, by number of labels and path. */
  readonly barePaths = new Map<number, Map<string, Set<string>>>();

  /**
   * Reads the usable patterns of `patterns`; with `exceptions`, leaves out
   * those with an ambiguous path, which never apply, and the bare domains,
   * which only targets cover.
   */
  constructor(patterns: readonly string[], exceptions: boolean) {
    for (const pattern of patterns) {
      const site = readSitePattern(pattern);
      if (site !== null && !(exceptions && isAmbiguousPath(site.path))) {
        this.add(site.host, site.path);
        const bare = exceptions ? null : bareDomain(site.host);
        if (bare !== null) {
          this.addBare(bare, site.path);
        }
      }
    }
  }

  private addBare(name: string, path: string): void {
    if (path === "") {
      this.bareDomains.add(name);
      return;
    }
    const labels = labelCount(name);
    const paths = this.barePaths.get(labels) ?? new Map<string, Set<string>>();
    addTo(paths, path, name);
    this.barePaths.set(labels, paths);
  }

  private add(host: SiteHost, path: string): void {
    if (host.kind === "ipv6") {
      if (path === "") {
        this.ipv6.add(host.address);
      } else {
        addTo(this.ipv6Paths, host.address, path);
      }
      return;
    }
    const name = host.kind === "domain" ? host.name : host.address;
    if (host.kind === "ipv4") {
      this.ipv4.add(name);
    }
    if (path === "") {
      this.domains.add(name);
    } else {
      addTo(this.domainPaths, path, name);
    }
  }
}

/** How many labels a domain has. */
function labelCount(name: string): number {
  return name.split(".").length;
}

/** Groups domains by how many labels they have. */
function byLabelCount(names: Iterable<string>): Map<number, Set<string>> {
  const groups = new Map<number, Set<string>>();
  for (const name of names) {
    addTo(groups, labelCount(name), name);
  }
  return groups;
}

/** Adds `value` to the set of `key` in `map`. */
function addTo<Key>(map: Map<Key, Set<string>>, key: Key, value: string): void {
  const set = map.get(key) ?? new Set<string>();
  set.add(value);
  map.set(key, set);
}

/**
 * The start of an address whose host is the IPv6 `address`, with any port:
 * capturing the scheme and the host like {@link ANY_HOST_START}, or nothing.
 */
function exactHostStart(address: string, capture: boolean): string {
  const host = `${escapeRegex(address)}(?::[0-9]*)?`;
  return capture
    ? `^(https?://)(?:[^/?]*@)?(${host})`
    : `^https?://[^/?]*${host}`;
}

/**
 * The rule that sends an IPv4-mapped IPv6 address (`[::ffff:7f00:1]`) to its
 * IPv4 form (`127.0.0.1`), which the core takes for the same host.
 */
function mappedToIpv4(address: string): [string, string] {
  const [a = 0, b = 0, c = 0, d = 0] = address.split(".").map(Number);
  const mapped = [(a << 8) | b, (c << 8) | d]
    .map((group) => group.toString(16))
    .join(":");
  return [
    `^(https?)://(?:[^/?]*@)?\\[::ffff:${mapped}\\]((?::[0-9]*)?[/?].*)$`,
    `\\1://${address}\\2`,
  ];
}

/** A rule's condition, without its resource types. */
type Condition = DynamicRule["condition"];

/** `requestDomains`, if there are any. */
function onDomains(domains: readonly string[] | undefined): Condition {
  return domains === undefined ? {} : { requestDomains: [...domains] };
}

/** Collects the rules of one rule set, numbering them from 1. */
class RuleList {
  readonly rules: DynamicRule[] = [];

  constructor(private readonly blockPageUrl: string) {}

  /**
   * A rule that redirects what it matches to the block page; its regex
   * captures the scheme and the host like {@link ANY_HOST_START}.
   */
  block(condition: Condition): void {
    this.add(
      BLOCK_PRIORITY,
      {
        type: "redirect",
        redirect: { regexSubstitution: `${this.blockPageUrl}?url=\\1\\2` },
      },
      condition,
    );
  }

  /**
   * Two rules, one per scheme, that redirect the host `name`, on any port and
   * none of its subdomains, to the block page, without a regex: in a
   * `urlFilter`, `|` is the start of the address and `^` a character that
   * can't go on a host name. Short of a regex, an address with user info gets
   * past them; the navigation listener still blocks it in a tab.
   */
  blockExactHost(name: string): void {
    for (const scheme of ["http", "https"]) {
      const site = `${scheme}://${name}`;
      this.add(
        BLOCK_PRIORITY,
        {
          type: "redirect",
          redirect: { url: `${this.blockPageUrl}?url=${site}` },
        },
        {
          requestDomains: [name],
          urlFilter: `|${site}^`,
          isUrlFilterCaseSensitive: false,
        },
      );
    }
  }

  /** A rule that lets what it matches through, whatever blocks it. */
  allow(condition: Condition): void {
    this.add(EXCEPTION_PRIORITY, { type: "allow" }, condition);
  }

  /** A rule that sends what `regexFilter` matches elsewhere, first. */
  normalize([regexFilter, regexSubstitution]: [string, string]): void {
    this.add(
      NORMALIZE_PRIORITY,
      { type: "redirect", redirect: { regexSubstitution } },
      { regexFilter },
    );
  }

  private add(
    priority: number,
    action: DynamicRule["action"],
    condition: Condition,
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
 * The targets with a path on one set of hosts: the domains and IPv4
 * addresses of the list, the bare domains of its `www.` targets with the same
 * number of labels, or one IPv6 address.
 */
interface PathTargets {
  /** The start of its regexes, capturing the scheme and the host. */
  start: string;
  /** Each path, with the `requestDomains` of its own rules, if any. */
  paths: { path: string; domains?: string[] }[];
  /** Makes the hosts of `path` blocked whole instead. */
  blockWhole(path: string): void;
}

/** Asks the browser about `start`, `body` and `.*`: the regex, if it takes it. */
type Attempt = (start: string, body: string) => Promise<string | null>;

/** The regexes that enforce one path. */
interface PathRegexes {
  /** Its own regexes. */
  regexes: string[];
  /** The blankets it relies on beyond the usual two, for all its hosts. */
  blankets: string[];
}

/**
 * The regexes for `path` after `start` (path-regex.ts), the most precise the
 * browser takes; `null` if it takes none.
 *
 * - Precise: its path, the path before an encoded separator, and the climb
 *   into it (or, refused, {@link ANY_CLIMB}).
 * - Refused that, the plain path alone, with every ambiguous path of its
 *   hosts blocked ({@link AMBIGUOUS_PATH}); for a path too long even for
 *   that, the plain path of its longest start the browser takes.
 * - Compact: one looser regex, with {@link ANY_CLIMB}; also shortened if
 *   need be.
 */
async function pathRegexes(
  start: string,
  path: string,
  compact: boolean,
  attempt: Attempt,
): Promise<PathRegexes | null> {
  if (!compact) {
    const plain = await attempt(start, pathRegex(path));
    const separator =
      plain === null
        ? null
        : ((await attempt(start, encodedSeparatorRegex(path, false))) ??
          (await attempt(start, encodedSeparatorRegex(path, true))));
    if (plain !== null && separator !== null) {
      const last = segments(path).at(-1) ?? "";
      const climb = await climbInto(start, last, attempt);
      return climb === null
        ? { regexes: [plain, separator], blankets: [ANY_CLIMB] }
        : { regexes: [plain, separator, climb], blankets: [] };
    }
  }
  for (let count = segments(path).length; count > 0; count -= 1) {
    const prefix = pathPrefix(path, count);
    const regex = await attempt(
      start,
      compact ? loosePathRegex(prefix) : plainPathRegex(prefix),
    );
    if (regex !== null) {
      return {
        regexes: [regex],
        blankets: [compact ? ANY_CLIMB : AMBIGUOUS_PATH],
      };
    }
  }
  return null;
}

/**
 * The climb regex for `segment`, or for a shorter start of it, which blocks
 * more; `null` if the browser takes none.
 */
async function climbInto(
  start: string,
  segment: string,
  attempt: Attempt,
): Promise<string | null> {
  const whole = await attempt(start, climbRegex(segment, true));
  if (whole !== null) {
    return whole;
  }
  for (let length = segment.length >> 1; length > 0; length >>= 1) {
    const part = await attempt(
      start,
      climbRegex(segment.slice(0, length), false),
    );
    if (part !== null) {
      return part;
    }
  }
  return null;
}

/**
 * The conditions of the rules for the targets with a path, at most `budget`
 * of them: for each set of hosts, its blanket rules and the regexes of each
 * path. A path that gets none, or no room, blocks its hosts whole. If the
 * precise rules would not fit, every path gets one looser regex.
 */
async function pathTargetConditions(
  groups: readonly PathTargets[],
  budget: number,
  isSupported: RegexCheck,
): Promise<Condition[]> {
  const attempt: Attempt = async (start, body) => {
    const regex = `${start}${body}.*`;
    return (await isSupported(regex, true)) ? regex : null;
  };
  let preciseCost = 0;
  for (const group of groups) {
    preciseCost += 4 + 3 * group.paths.length;
  }
  const compact = preciseCost > budget;
  const found = await Promise.all(
    groups.map(async (group) => ({
      group,
      paths: await Promise.all(
        group.paths.map((target) =>
          pathRegexes(group.start, target.path, compact, attempt),
        ),
      ),
    })),
  );

  const conditions: Condition[] = [];
  let left = budget;
  for (const { group, paths } of found) {
    const bodies = new Set([ENCODED_CHARACTER, EMPTY_SEGMENT]);
    for (const path of paths) {
      for (const body of path?.blankets ?? []) {
        bodies.add(body);
      }
    }
    const blankets = await Promise.all(
      [...bodies].map((body) => attempt(group.start, body)),
    );
    const usable = blankets.every((regex) => regex !== null);
    let cost = blankets.length;
    const own: Condition[] = [];
    const ownDomains = new Set<string>();
    group.paths.forEach((target, at) => {
      const regexes = paths[at]?.regexes;
      if (!usable || regexes === undefined || cost + regexes.length > left) {
        group.blockWhole(target.path);
        return;
      }
      cost += regexes.length;
      for (const name of target.domains ?? []) {
        ownDomains.add(name);
      }
      for (const regexFilter of regexes) {
        own.push({ ...onDomains(target.domains), regexFilter });
      }
    });
    if (own.length === 0) {
      continue;
    }
    left -= cost;
    // The blankets cover the hosts of the paths that got rules.
    const domains = ownDomains.size > 0 ? [...ownDomains].sort() : undefined;
    for (const regexFilter of blankets) {
      conditions.push({
        ...onDomains(domains),
        regexFilter: regexFilter ?? "",
      });
    }
    conditions.push(...own);
  }
  return conditions.map((condition) => ({
    ...condition,
    isUrlFilterCaseSensitive: false,
  }));
}

/**
 * The conditions of the `allow` rules for the exceptions with a path, those
 * the browser takes.
 */
async function pathExceptionConditions(
  exceptions: Sites,
  isSupported: RegexCheck,
): Promise<Condition[]> {
  const candidates: Condition[] = [];
  for (const [path, domains] of exceptions.domainPaths) {
    candidates.push({
      requestDomains: [...domains].sort(),
      regexFilter: `${ANY_HOST_PLAIN}${exceptionPathRegex(path)}`,
    });
  }
  for (const [address, paths] of exceptions.ipv6Paths) {
    for (const path of paths) {
      candidates.push({
        regexFilter: `${exactHostStart(address, false)}${exceptionPathRegex(path)}`,
      });
    }
  }
  const taken = await Promise.all(
    candidates.map((condition) =>
      isSupported(condition.regexFilter ?? "", false),
    ),
  );
  return candidates
    .filter((_condition, at) => taken[at] === true)
    .map((condition) => ({ ...condition, isUrlFilterCaseSensitive: false }));
}

/**
 * Builds the rules that enforce `list`, with ids from 1, or none if none of
 * its targets is usable. Patterns keitora-core could not use are skipped, and
 * so is an exception with an ambiguous path, which could never apply.
 *
 * @param blockPageUrl the block page's full address, from `runtime.getURL`.
 * @param isSupported asked about every regex built from a path or from a
 *   number of labels.
 */
export async function blockingRules(
  list: SiteList,
  blockPageUrl: string,
  isSupported: RegexCheck,
): Promise<DynamicRule[]> {
  const targets = new Sites(list.sitePatterns, false);
  const exceptions = new Sites(list.exceptions, true);
  const exempted = await pathExceptionConditions(exceptions, isSupported);

  const groups: PathTargets[] = [];
  if (targets.domainPaths.size > 0) {
    groups.push({
      start: ANY_HOST_START,
      paths: [...targets.domainPaths].map(([path, domains]) => ({
        path,
        domains: [...domains].sort(),
      })),
      blockWhole: (path) => {
        for (const name of targets.domainPaths.get(path) ?? []) {
          targets.domains.add(name);
        }
      },
    });
  }
  for (const [labels, barePaths] of targets.barePaths) {
    groups.push({
      start: labelsStart(labels),
      paths: [...barePaths].map(([path, names]) => ({
        path,
        domains: [...names].sort(),
      })),
      blockWhole: (path) => {
        for (const name of barePaths.get(path) ?? []) {
          targets.bareDomains.add(name);
        }
      },
    });
  }
  for (const [address, paths] of targets.ipv6Paths) {
    groups.push({
      start: exactHostStart(address, true),
      paths: [...paths].map((path) => ({ path })),
      blockWhole: () => {
        targets.ipv6.add(address);
      },
    });
  }
  // Every regex rule other than those of the paths: the host rule, the bare
  // domains by number of labels and the IPv6 addresses (each with room for
  // those blocked whole as a fallback), the IPv4-mapped forms, the exceptions
  // and the trailing dots.
  const others =
    1 +
    byLabelCount(targets.bareDomains).size +
    targets.barePaths.size +
    targets.ipv6.size +
    targets.ipv6Paths.size +
    targets.ipv4.size +
    exceptions.ipv6.size +
    exempted.length +
    1;
  const paths = await pathTargetConditions(
    groups,
    MAX_REGEX_RULES - others,
    isSupported,
  );

  const rules = new RuleList(blockPageUrl);
  if (targets.domains.size > 0) {
    rules.block({
      requestDomains: [...targets.domains].sort(),
      regexFilter: ANY_HOST,
    });
  }
  for (const [labels, names] of byLabelCount(targets.bareDomains)) {
    const requestDomains = [...names].sort();
    const regexFilter = `${labelsStart(labels)}[/?].*$`;
    if (await isSupported(regexFilter, true)) {
      rules.block({ requestDomains, regexFilter });
    } else {
      requestDomains.forEach((name) => {
        rules.blockExactHost(name);
      });
    }
  }
  for (const address of [...targets.ipv6].sort()) {
    rules.block({ regexFilter: `${exactHostStart(address, true)}[/?#].*$` });
  }
  for (const condition of paths) {
    rules.block(condition);
  }
  if (rules.rules.length === 0) {
    return [];
  }

  if (exceptions.domains.size > 0) {
    rules.allow({ requestDomains: [...exceptions.domains].sort() });
  }
  for (const address of [...exceptions.ipv6].sort()) {
    rules.allow({ regexFilter: `${exactHostStart(address, false)}[/?#].*$` });
  }
  for (const condition of exempted) {
    rules.allow(condition);
  }

  for (const address of [...targets.ipv4].sort()) {
    rules.normalize(mappedToIpv4(address));
  }
  rules.normalize([TRAILING_DOTS, "\\1\\2\\3"]);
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
 *
 * It also says when nothing is blocked any more: `onEmpty` is called each
 * time {@link apply} was last given no rules and the browser has none left,
 * whether an update removed them, now or in a later try, or there were none.
 * A newer rule set that is waiting silences it.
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

  constructor(
    private readonly dnr: WorkerApi["declarativeNetRequest"],
    private readonly onEmpty: () => void = () => undefined,
  ) {}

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
          if (next.length === 0 && this.isLatest()) {
            this.onEmpty();
          }
        } else if (this.isLatest()) {
          this.tryAgain(next);
        }
      }
    } finally {
      this.busy = false;
    }
  }

  /** Whether no newer rule set came during the last update. */
  private isLatest(): boolean {
    return this.wanted === null;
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
