// SPDX-License-Identifier: MIT OR Apache-2.0

// The dynamic `declarativeNetRequest` rules that enforce a blocklist, and the
// one place that writes them.
//
// Every request a rule matches is redirected to the block page, with the
// scheme and host of the request in the page's `url` parameter, so that the
// page names the site that was blocked (T-4.4's `blockedHost`). The host comes
// from the request itself, through `regexSubstitution`, because a rule for
// `reddit.com` also catches `old.reddit.com`. Chrome allows 1,000 regex rules
// at most, so the domains and IPv4 addresses of the whole list share one rule
// (`requestDomains` covers each with its subdomains, by whole labels); only an
// IPv6 address, which must match exactly, needs a rule of its own.

import type {
  ExistingRule,
  RedirectRule,
  ResourceType,
  WorkerApi,
} from "./api";
import { readSitePattern } from "./patterns";

/** Pages and frames: what a person sees. Images and scripts pass. */
const RESOURCE_TYPES: ResourceType[] = ["main_frame", "sub_frame"];

/**
 * Matches every http(s) address, capturing its scheme (`\1`) and its host
 * with any port (`\2`), and skipping any user info. It must match every
 * request its rule's other conditions select: a rule whose regex did not
 * match would let the request through.
 */
const ANY_HOST = "^(https?://)(?:[^/?#]*@)?([^/?#]*).*$";

/** The block page, as `runtime.getURL` names it. */
export const BLOCK_PAGE_PATH = "block-page/index.html";

/**
 * Builds the redirect rules for the site patterns of a blocklist, with ids
 * from 1. Patterns keitora-core could not use are skipped, and so, until
 * T-4.3, are those with a path: such a target covers part of a site only, so
 * blocking the whole host would block too much.
 *
 * @param blockPageUrl the block page's full address, from `runtime.getURL`.
 */
export function redirectRules(
  patterns: readonly string[],
  blockPageUrl: string,
): RedirectRule[] {
  const domains = new Set<string>();
  const exactHosts = new Set<string>();
  for (const pattern of patterns) {
    const site = readSitePattern(pattern);
    if (site === null || site.path !== "") {
      continue;
    }
    const { host } = site;
    if (host.kind === "domain") {
      domains.add(host.name);
    } else if (host.kind === "ipv4") {
      domains.add(host.address);
      // keitora-core reads an IPv4-mapped IPv6 address as its IPv4 address.
      exactHosts.add(`[::ffff:${ipv4ToHex(host.address)}]`);
    } else {
      exactHosts.add(host.address);
    }
  }

  const substitution = `${blockPageUrl}?url=\\1\\2`;
  const rules: RedirectRule[] = [];
  const add = (condition: Omit<RedirectRule["condition"], "resourceTypes">) => {
    rules.push({
      id: rules.length + 1,
      priority: 1,
      action: {
        type: "redirect",
        redirect: { regexSubstitution: substitution },
      },
      condition: { ...condition, resourceTypes: [...RESOURCE_TYPES] },
    });
  };
  if (domains.size > 0) {
    add({ requestDomains: [...domains].sort(), regexFilter: ANY_HOST });
  }
  for (const host of [...exactHosts].sort()) {
    add({ regexFilter: exactHostRegex(host) });
  }
  return rules;
}

/** `127.0.0.1` as the two hexadecimal groups WHATWG writes: `7f00:1`. */
function ipv4ToHex(address: string): string {
  const [a = 0, b = 0, c = 0, d = 0] = address.split(".").map(Number);
  return [(a << 8) | b, (c << 8) | d]
    .map((group) => group.toString(16))
    .join(":");
}

/**
 * A regex like {@link ANY_HOST} that matches only addresses whose host is
 * exactly `host` (an IPv6 address in brackets), with or without a port.
 */
function exactHostRegex(host: string): string {
  const escaped = host.replace(/[[\].]/g, "\\$&");
  return `^(https?://)(?:[^/?#]*@)?(${escaped}(?::[0-9]*)?)[/?#].*$`;
}

/**
 * Keeps the extension's dynamic rules equal to the latest rule set it is
 * given. Each change is one `updateDynamicRules` call that removes every
 * existing rule and adds the new ones, which Chrome applies atomically: there
 * is never a moment with no rule in place, and an update Chrome refuses
 * leaves the previous rules as they were. Changes are applied one at a time,
 * and a change that arrives during an update replaces any still waiting. A
 * rule set equal to the one this object last applied is not written again.
 */
export class RuleSync {
  /** The rule set still to apply, if any. */
  private wanted: RedirectRule[] | null = null;
  /** Whether {@link flush} is running. */
  private busy = false;
  /** The last rule set applied, as JSON; `null` before the first. */
  private applied: string | null = null;

  constructor(private readonly dnr: WorkerApi["declarativeNetRequest"]) {}

  /** Makes `rules` the extension's dynamic rules, soon. */
  apply(rules: RedirectRule[]): void {
    this.wanted = rules;
    if (!this.busy) {
      void this.flush();
    }
  }

  private async flush(): Promise<void> {
    this.busy = true;
    try {
      while (this.wanted !== null) {
        const next = this.wanted;
        this.wanted = null;
        await this.replace(next);
      }
    } finally {
      this.busy = false;
    }
  }

  private async replace(next: RedirectRule[]): Promise<void> {
    const json = JSON.stringify(next);
    if (json === this.applied) {
      return;
    }
    try {
      const current: ExistingRule[] = await this.dnr.getDynamicRules();
      if (current.length === 0 && next.length === 0) {
        this.applied = json;
        return;
      }
      await this.dnr.updateDynamicRules({
        removeRuleIds: current.map((rule) => rule.id),
        addRules: next,
      });
      this.applied = json;
    } catch (error) {
      // Chrome changed nothing: the rules in place stay, which fails closed.
      console.warn("Keitora: the blocking rules could not be updated", error);
    }
  }
}
